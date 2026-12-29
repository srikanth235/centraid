use centraid_domain::apps::reminders::{BY_ID, TaskDetail};
use centraid_domain::read::Args;
use serde_json::json;

use crate::room_support::{
    change_moment, change_option, change_text, command, open, phone, reader, tap, text,
};

fn task(handle: &centraid_core::Handle, id: &str) -> TaskDetail {
    reader(handle)
        .run(&BY_ID, &Args::new().text("id", id))
        .expect("the reminder")
        .rows
        .remove(0)
}

fn add(handle: &centraid_core::Handle, input: serde_json::Value) -> String {
    let key = input["title"].as_str().expect("a title").to_owned();
    command(handle, "task.add", input, &key)["id"]
        .as_str()
        .expect("an id")
        .to_owned()
}

#[test]
fn a_reminders_repeat_opens_the_shared_sheet_and_says_the_rule_and_the_next_date() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "repeat-sheet");
    let id = add(&handle, json!({ "title": "Gym", "due": "2026-11-26" }));
    let form = open(&handle, &format!("reminders/task/{id}/edit"), false);
    let page = |shown: &centraid_api_proto::core_v1::RoomResponse| {
        text(shown.shown.last().expect("a room"))
    };

    let sheet = page(&change_option(
        &handle,
        form.instance,
        "field/repeat",
        "custom",
    ));
    assert!(sheet.contains("Next one"), "{sheet}");
    assert!(sheet.contains("Thursday, whenever you tick it"), "{sheet}");
    assert!(sheet.contains("A week after you tick it"), "{sheet}");
    let sheet = page(&change_option(
        &handle,
        form.instance,
        "field/weekday",
        "MO",
    ));
    assert!(
        sheet.contains("Every Monday and Thursday. Next: Monday 30 November."),
        "{sheet}"
    );

    let sheet = page(&change_option(
        &handle,
        form.instance,
        "field/next_one",
        "completion",
    ));
    assert!(!sheet.contains("field/weekday"), "{sheet}");
    assert!(
        sheet.contains(
            "Weekly, from the day you do it. If you do it today, next: Thursday 3 December."
        ),
        "{sheet}"
    );
    let sheet = page(&change_text(&handle, form.instance, "field/interval", "3"));
    assert!(sheet.contains("3 weeks after you tick it"), "{sheet}");
    let back = page(&tap(&handle, form.instance, "form/save"));
    assert!(
        back.contains("Every 3 weeks, from the day you do it"),
        "{back}"
    );
    assert_eq!(
        task(&handle, &id).rule,
        None,
        "nothing is written before Save"
    );

    tap(&handle, form.instance, "form/save");
    let kept = task(&handle, &id);
    assert_eq!(kept.rule.as_deref(), Some("FREQ=WEEKLY;INTERVAL=3"));
    assert_eq!(kept.anchor, "completion");
    let detail = open(&handle, &format!("reminders/task/{id}"), false);
    assert!(
        text(&detail).contains("Every 3 weeks, from the day you do it"),
        "{}",
        text(&detail)
    );
    let done = command(&handle, "task.complete", json!({ "id": id }), "done");
    assert_eq!(done["next_due"], "2026-12-17");
}

#[test]
fn a_repeat_and_what_it_counts_from_are_taken_back_by_one_undo() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "repeat-undo");
    let id = add(
        &handle,
        json!({ "title": "Plants", "due": "2026-11-26", "rule": "FREQ=WEEKLY;BYDAY=TH" }),
    );
    open(&handle, "reminders/inbox", true);
    let form = open(&handle, &format!("reminders/task/{id}/edit"), false);
    change_option(&handle, form.instance, "field/repeat", "custom");
    change_option(&handle, form.instance, "field/next_one", "completion");
    tap(&handle, form.instance, "form/save");
    let saved = tap(&handle, form.instance, "form/save");
    let kept = task(&handle, &id);
    assert_eq!(
        (kept.rule.as_deref(), kept.anchor.as_str()),
        (Some("FREQ=WEEKLY"), "completion")
    );
    let list = saved.shown.last().expect("the list");
    tap(&handle, list.instance, "status/undo");
    let back = task(&handle, &id);
    assert_eq!(
        (back.rule.as_deref(), back.anchor.as_str()),
        (Some("FREQ=WEEKLY;BYDAY=TH"), "scheduled")
    );
}

#[test]
fn a_quick_choice_counts_from_the_date_and_a_reminder_with_no_date_takes_the_first_one() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "repeat-first");
    let form = open(&handle, "reminders/new", false);
    change_text(&handle, form.instance, "field/title", "Pay the rent");
    change_option(&handle, form.instance, "field/repeat", "custom");
    change_option(&handle, form.instance, "field/freq", "weekly");
    change_option(&handle, form.instance, "field/weekday", "TH");
    let sheet = change_option(&handle, form.instance, "field/weekday", "TU");
    assert!(
        text(&sheet.shown[0]).contains("Every Tuesday."),
        "{}",
        text(&sheet.shown[0])
    );
    let back = tap(&handle, form.instance, "form/save");
    assert!(
        text(back.shown.last().expect("the form")).contains("2026-12-01"),
        "{}",
        text(back.shown.last().expect("the form"))
    );
    change_option(&handle, form.instance, "field/repeat", "monthly");
    change_moment(&handle, form.instance, "field/due", "2026-12-03");
    tap(&handle, form.instance, "form/save");
    let made = reader(&handle)
        .run(&centraid_domain::apps::reminders::INBOX, &Args::new())
        .expect("the inbox")
        .rows
        .remove(0);
    assert_eq!(made.rule.as_deref(), Some("FREQ=MONTHLY"));
    assert_eq!(made.anchor, "scheduled");
    assert_eq!(made.due.as_deref(), Some("2026-12-03"));
}

#[test]
fn changing_when_a_repeat_ends_keeps_the_days_the_sheet_has_no_control_for() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "repeat-kept");
    let id = add(
        &handle,
        json!({ "title": "Review", "due": "2026-11-27", "rule": "FREQ=MONTHLY;BYDAY=-1FR" }),
    );
    let form = open(&handle, &format!("reminders/task/{id}/edit"), false);
    change_option(&handle, form.instance, "field/repeat", "custom");
    let sheet = change_option(&handle, form.instance, "field/repeat_ends", "after");
    assert!(text(&sheet.shown[0]).contains("the last Friday"));
    tap(&handle, form.instance, "form/save");
    tap(&handle, form.instance, "form/save");
    assert_eq!(
        task(&handle, &id).rule.as_deref(),
        Some("FREQ=MONTHLY;BYDAY=-1FR;COUNT=10")
    );
}
