//! The Earlier versions page of a reminder against board VersionsTask: each line names what changed.

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::reminders::OPEN_BY_DUE;
use centraid_domain::read::Args;
use serde_json::json;

use crate::promise_support::{
    A_SITTING, clock, command, last, phone, phone_at, push, read, rendered, send, tap,
};

#[test]
fn each_version_of_a_reminder_says_its_priority_its_lead_and_its_repeat() {
    let dir = tempfile::tempdir().expect("dir");
    let clock = clock();
    let handle = phone_at(dir.path(), "history", clock.clone());
    let task = command(
        &handle,
        "task.add",
        json!({ "title": "Pay rent", "due": "2026-11-03T09:00", "priority": 5, "reminders": [1440] }),
        "add",
    )["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    clock.advance_ms(A_SITTING);
    command(
        &handle,
        "task.edit",
        json!({ "id": task, "priority": 0, "reminders": [] }),
        "plain",
    );
    clock.advance_ms(A_SITTING);
    command(
        &handle,
        "task.edit",
        json!({ "id": task, "rule": "FREQ=MONTHLY" }),
        "monthly",
    );
    let page = rendered(&push(&handle, &format!("reminders/task/{task}/versions")));
    for line in [
        "#version/current \"Added a repeat\"",
        "#version/2 \"Removed the priority and alert\"",
        "#version/1 \"Added the reminder\"",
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
    let filtering = |shown: &wire::RoomShown| {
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
fn changing_a_due_date_and_going_back_keeps_the_filtered_list_and_scroll_position() {
    use crate::promise_support::open;
    use crate::room_support::change_moment;
    use wire::{room::State, room_block::Kind};

    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "due-back");
    let add = |title| {
        command(
            &handle,
            "task.add",
            json!({"title": title, "due": "2026-11-26"}),
            title,
        )["id"]
            .as_str()
            .expect("task")
            .to_owned()
    };
    let anchor = add("Keep this row");
    let moved = add("Move to tomorrow");
    let hidden = add("Filtered out");
    command(
        &handle,
        "flag.set",
        json!({"ids":[anchor,moved],"flag":"starred"}),
        "star",
    );
    let page = open(&handle, "reminders/smart/today");
    let filtered = last(send(&handle, &page, tap("reminders-filter-show-starred")));
    let anchor_row = format!("task/{anchor}");
    let moved_row = format!("task/{moved}");
    assert!(rendered(&filtered).contains(&anchor_row));
    assert!(rendered(&filtered).contains(&moved_row));
    assert!(!rendered(&filtered).contains(&hidden));
    send(
        &handle,
        &filtered,
        wire::room_event::Kind::Scrolled(wire::RoomScrolled {
            anchor_selector_id: anchor_row.clone(),
            anchor_fraction_milli: 420,
        }),
    );
    let detail = last(send(&handle, &filtered, tap(&moved_row)));
    let Some(State::Ready(ready)) = &detail.room.as_ref().expect("detail").state else {
        panic!("The row must open the task");
    };
    let due = ready
        .blocks
        .iter()
        .find_map(|block| match &block.kind {
            Some(Kind::Facts(card)) => card.facts.iter().find(|fact| fact.moment.is_some()),
            _ => None,
        })
        .expect("a date picker");
    let updated = last(change_moment(
        &handle,
        detail.instance,
        &due.open_selector_id,
        "2026-11-27",
    ));
    assert_eq!(updated.instance, detail.instance);
    let back = &updated
        .room
        .as_ref()
        .expect("detail")
        .header
        .as_ref()
        .expect("header")
        .back
        .as_ref()
        .expect("Back")
        .selector_id;
    let returned = last(send(&handle, &updated, tap(back)));
    assert_eq!(returned.instance, filtered.instance);
    let room = returned.room.as_ref().expect("Today");
    let place = room.restore.as_ref().expect("restore on Back");
    assert_eq!(place.anchor_selector_id, anchor_row);
    assert_eq!(place.anchor_fraction_milli, 420);
    assert!(
        room.header
            .as_ref()
            .and_then(|h| h.filter.as_ref())
            .is_some_and(|f| f.filtering)
    );
    let visible = rendered(&returned);
    assert!(visible.contains(&anchor_row), "{visible}");
    assert!(!visible.contains(&hidden), "{visible}");
    assert!(!visible.contains(&moved_row), "{visible}");
    let tasks = read(&handle, &OPEN_BY_DUE, &Args::new());
    let moved = tasks
        .iter()
        .find(|task| task.id == moved)
        .expect("same task");
    assert_eq!(moved.due.as_deref(), Some("2026-11-27"));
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

#[test]
fn a_subtask_can_be_snoozed_from_its_parents_page() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "subtask-snooze");
    let id = |input, key: &str| {
        command(&handle, "task.add", input, key)["id"]
            .as_str()
            .expect("an id")
            .to_owned()
    };
    let parent = id(json!({ "title": "Move" }), "parent");
    let child = id(
        json!({ "title": "Pack", "parent_id": parent, "due": "2026-11-26T09:00" }),
        "child",
    );
    for key in [
        format!("reminders/task/{parent}"),
        format!("reminders/task/{parent}/edit"),
    ] {
        let mut page = push(&handle, &key);
        if key.ends_with("/edit") {
            page = last(send(
                &handle,
                &page,
                wire::room_event::Kind::Change(wire::RoomChange {
                    selector_id: "field/more".to_owned(),
                    seq: 1,
                    value: Some(wire::room_change::Value::Flag(true)),
                }),
            ));
        }
        let drawn = rendered(&page);
        let snooze = format!("sub/{child}/menu/snooze");
        assert!(drawn.contains(&snooze), "{key}: {drawn}");
        let after = last(send(&handle, &page, tap(&snooze)));
        assert_eq!(
            after.room.as_ref().expect("a room").key,
            format!("snooze/{child}"),
            "{key}"
        );
    }
}

#[test]
fn complete_all_completes_none_when_one_cannot_be() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "catch-up-all-or-nothing");
    let ids: Vec<String> = [("Water plants", "01"), ("Pay rent", "02")]
        .into_iter()
        .map(|(title, day)| {
            command(
                &handle,
                "task.add",
                json!({ "title": title, "due": format!("2026-11-{day}T09:00") }),
                title,
            )["id"]
                .as_str()
                .expect("an id")
                .to_owned()
        })
        .collect();
    let page = push(&handle, "reminders/catch-up");
    command(
        &handle,
        "entity.trash",
        json!({ "ids": [ids[1]] }),
        "behind-its-back",
    );
    send(&handle, &page, tap("catch-up/complete-all"));
    let still_open: Vec<String> = read(&handle, &OPEN_BY_DUE, &Args::new())
        .into_iter()
        .map(|task| task.id)
        .collect();
    assert_eq!(still_open, [ids[0].clone()]);
}

#[test]
fn a_priority_reminder_is_read_with_its_second_line() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "priority-spoken");
    command(
        &handle,
        "task.add",
        json!({ "title": "Pay rent", "due": "2026-11-27T09:00", "priority": 1 }),
        "add",
    );
    let page = rendered(&push(&handle, "reminders/inbox"));
    assert!(page.contains("Pay rent, high priority, "), "{page}");
}

#[test]
fn unticking_a_repeating_reminder_leaves_one_and_says_when_a_changed_next_one_stays() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "untick-repeating");
    let id = command(
        &handle,
        "task.add",
        json!({ "title": "Water the plants", "due": "2026-11-05", "rule": "FREQ=WEEKLY" }),
        "water",
    )["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    let open_tasks = || {
        read(&handle, &OPEN_BY_DUE, &Args::new())
            .into_iter()
            .map(|task| (task.id, task.due.unwrap_or_default()))
            .collect::<Vec<_>>()
    };
    let page = push(&handle, &format!("reminders/task/{id}"));
    let ticked = last(send(&handle, &page, tap("task/done")));
    assert_eq!(open_tasks().len(), 1);
    let unticked = last(send(&handle, &ticked, tap("task/done")));
    assert_eq!(open_tasks(), [(id.clone(), "2026-11-05".to_owned())]);
    assert!(!rendered(&unticked).contains("The next one stays"));

    let ticked = last(send(&handle, &unticked, tap("task/done")));
    let next = open_tasks().remove(0).0;
    command(
        &handle,
        "task.edit",
        json!({ "id": next, "title": "Water the ferns" }),
        "changed",
    );
    let unticked = rendered(&last(send(&handle, &ticked, tap("task/done"))));
    assert!(
        unticked.contains("The next one stays, because you changed it."),
        "{unticked}"
    );
    assert_eq!(open_tasks().len(), 2);
}

#[test]
fn undo_waits_for_the_original_reminder_list_and_section_before_reverting_any_field() {
    use crate::promise_support::open;
    use crate::room_support::{change_flag, change_option, change_text, status_of};
    use centraid_domain::apps::entity::REVISION_HEAD;

    for (with_section, remove_section, change_star) in [
        (false, false, false),
        (true, false, true),
        (true, true, false),
    ] {
        let dir = tempfile::tempdir().expect("dir");
        let h = phone(dir.path(), "undo-list");
        let list = |name| {
            command(
                &h,
                "container.create",
                json!({"kind":"task_list","title":name}),
                name,
            )["id"]
                .as_str()
                .expect("list")
                .to_owned()
        };
        let home = list("Home");
        let work = list("Work");
        let section = with_section.then(|| {
            command(
                &h,
                "task_list.section_add",
                json!({"id":home,"title":"Walls"}),
                "walls",
            )["section_id"]
                .clone()
        });
        let id = command(
            &h,
            "task.add",
            json!({"title":"Paint","parent_id":home,"section_id":section,"due":"2027-02-01T09:00"}),
            "add",
        )["id"]
            .as_str()
            .expect("task")
            .to_owned();
        let task = || read(&h, &OPEN_BY_DUE, &Args::new()).remove(0);
        let history = || read(&h, &REVISION_HEAD, &Args::new().text("id", &id)).remove(0);
        let before = task();
        let detail = open(&h, &format!("reminders/task/{id}"));
        let editor = last(send(&h, &detail, tap("key/edit")));
        change_text(&h, editor.instance, "field/title", "Primer");
        change_option(&h, editor.instance, "field/parent_id/choice", &work);
        if change_star {
            change_flag(&h, editor.instance, "field/star", true);
        }
        let saved = last(send(&h, &editor, tap("form/save")));
        let after = task();
        assert_eq!(after.title, "Primer");
        assert_eq!(after.parent_id, Some(work));
        assert_eq!(after.starred_at.is_some(), change_star);
        assert_eq!(history().count, 1);
        if remove_section {
            command(
                &h,
                "task_list.section_remove",
                json!({"id":home,"section_id":section}),
                "remove",
            );
        } else {
            command(&h, "entity.trash", json!({"ids":[home]}), "trash");
        }
        let refused = last(send(&h, &saved, tap("status/undo")));
        let line = status_of(&refused).expect("a refusal");
        assert!(line.refused, "{}", line.sentence);
        assert_eq!(line.action_selector_id, "status/undo");
        assert_eq!(task(), after);
        assert_eq!(history().count, 1);
        if !remove_section {
            command(&h, "entity.restore", json!({"id":home}), "restore");
            let retried = last(send(&h, &refused, tap("status/undo")));
            assert!(!status_of(&retried).expect("a retry").refused);
            assert_eq!(task(), before);
            assert_eq!(history().count, 0);
        }
    }
}

#[test]
fn an_open_editor_cannot_clear_a_newer_star_or_commit_the_rest_of_a_stale_save() {
    use crate::promise_support::open;
    use crate::room_support::{change_flag, change_text, status_of};
    use centraid_domain::apps::entity::REVISION_HEAD;

    let dir = tempfile::tempdir().expect("dir");
    let clock = clock();
    let h = phone_at(dir.path(), "stale-unstar", clock.clone());
    let id = command(
        &h,
        "task.add",
        json!({"title":"Paint","due":"2027-02-01T09:00"}),
        "add",
    )["id"]
        .as_str()
        .expect("task")
        .to_owned();
    let task = || read(&h, &OPEN_BY_DUE, &Args::new()).remove(0);
    command(&h, "flag.set", json!({"id":id,"flag":"starred"}), "initial");
    let before = task();
    let detail = open(&h, &format!("reminders/task/{id}"));
    let editor = last(send(&h, &detail, tap("key/edit")));
    change_text(&h, editor.instance, "field/title", "Primer");
    change_flag(&h, editor.instance, "field/star", false);
    command(&h, "flag.clear", json!({"id":id,"flag":"starred"}), "clear");
    clock.advance_ms(60_000);
    command(&h, "flag.set", json!({"id":id,"flag":"starred"}), "again");
    let latest = task();
    assert_ne!(before.starred_at, latest.starred_at);
    let refused = last(send(&h, &editor, tap("form/save")));
    assert!(status_of(&refused).expect("a refusal").refused);
    assert_eq!(task(), latest);
    assert_eq!(
        read(&h, &REVISION_HEAD, &Args::new().text("id", &id))[0].count,
        0
    );
}
