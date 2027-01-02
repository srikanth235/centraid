use centraid_domain::apps::reminders::{BY_ID, INBOX, TaskDetail};
use centraid_domain::read::Args;
use serde_json::json;

use crate::room_support::{
    change_text, change_text_seq, command, first, open, phone, reader, tap, text,
};

fn inbox(handle: &centraid_core::Handle) -> Vec<(String, Option<String>, Option<String>)> {
    reader(handle)
        .run(&INBOX, &Args::new())
        .expect("the inbox")
        .rows
        .into_iter()
        .map(|row| (row.title, row.due, row.rule))
        .collect()
}

fn detail(handle: &centraid_core::Handle, id: &str) -> TaskDetail {
    reader(handle)
        .run(&BY_ID, &Args::new().text("id", id))
        .expect("the reminder")
        .rows
        .remove(0)
}

#[test]
fn a_new_reminders_title_fills_its_date_and_repeat_and_takes_them_back() {
    let dir = tempfile::tempdir().expect("dir");
    let h = phone(dir.path(), "typed-form");
    let form = open(&h, "reminders/new", false);
    let page = text(&first(change_text(
        &h,
        form.instance,
        "field/title",
        "Gym every Mon and Thu at 7am",
    )));
    assert!(
        page.contains("read \"every Mon and Thu | at 7am\""),
        "{page}"
    );
    assert!(
        page.contains("\"Every Monday and Thursday\" x#typed/repeat/keep"),
        "{page}"
    );
    assert!(page.contains("30 Nov"), "{page}");

    let page = text(&first(tap(&h, form.instance, "typed/repeat/keep")));
    assert!(page.contains("read \"at 7am\""), "{page}");
    assert!(!page.contains("typed/repeat/keep"), "{page}");

    let page = text(&first(change_text_seq(
        &h,
        form.instance,
        "field/title",
        2,
        "Gym",
    )));
    assert!(!page.contains("typed/"), "{page}");

    first(change_text_seq(
        &h,
        form.instance,
        "field/title",
        3,
        "Pay the rent every 1st",
    ));
    tap(&h, form.instance, "form/save");
    assert_eq!(
        inbox(&h),
        [(
            "Pay the rent".to_owned(),
            Some("2026-12-01".to_owned()),
            Some("FREQ=MONTHLY;BYMONTHDAY=1".to_owned())
        )]
    );
}

#[test]
fn a_name_that_already_says_every_monday_is_left_as_it_is_when_edited() {
    let dir = tempfile::tempdir().expect("dir");
    let h = phone(dir.path(), "typed-edit");
    let id = command(
        &h,
        "task.add",
        json!({ "title": "Check the bins every Monday" }),
        "bins",
    )["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    let form = open(&h, &format!("reminders/task/{id}/edit"), false);
    let page = text(&first(change_text(
        &h,
        form.instance,
        "field/title",
        "Check all the bins every Monday",
    )));
    assert!(!page.contains("typed/"), "{page}");
    tap(&h, form.instance, "form/save");
    let kept = detail(&h, &id);
    assert_eq!(kept.title, "Check all the bins every Monday");
    assert_eq!((kept.due, kept.rule), (None, None));
}

#[test]
fn words_carried_from_home_stay_words_and_a_repeat_typed_after_them_is_read() {
    let dir = tempfile::tempdir().expect("dir");
    let h = phone(dir.path(), "typed-home");
    let mut home = open(&h, "home", true);
    if text(&home).contains("welcome/start") {
        let connect = first(tap(&h, home.instance, "welcome/start"));
        home = first(tap(&h, connect.instance, "connect/continue"));
    }
    let sheet = first(tap(&h, home.instance, "home/add"));
    let sheet = first(change_text(
        &h,
        sheet.instance,
        "field/words",
        "Dentist tomorrow",
    ));
    let form = first(tap(&h, sheet.instance, "add/reminder"));
    let page = text(&form);
    assert!(
        page.contains("\"Dentist tomorrow\"") && !page.contains("typed/"),
        "{page}"
    );
    let page = text(&first(change_text(
        &h,
        form.instance,
        "field/title",
        "Dentist tomorrow every Monday",
    )));
    assert!(page.contains("read \"every Monday\""), "{page}");
    tap(&h, form.instance, "form/save");
    assert_eq!(
        inbox(&h),
        [(
            "Dentist tomorrow".to_owned(),
            Some("2026-11-30".to_owned()),
            Some("FREQ=WEEKLY;BYDAY=MO".to_owned())
        )]
    );
}

#[test]
fn a_time_typed_alone_in_the_title_is_the_next_time_it_comes() {
    let dir = tempfile::tempdir().expect("dir");
    let h = phone(dir.path(), "typed-title-time");
    for (words, due) in [
        ("Run 10:01", "2026-11-26T10:01"),
        ("Rest 7am", "2026-11-27T07:00"),
    ] {
        let form = open(&h, "reminders/new", false);
        change_text(&h, form.instance, "field/title", words);
        tap(&h, form.instance, "form/save");
        let title = words.split(' ').next().expect("a word");
        assert!(
            inbox(&h).contains(&(title.to_owned(), Some(due.to_owned()), None)),
            "{words}: {:?}",
            inbox(&h)
        );
    }
}
