use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use centraid_domain::apps::people as reads;
use centraid_domain::read::Args;
use centraid_vault::alerts::birthdays::Rule;
use serde_json::json;

use super::promise_support::{command, last, open, phone, push, read, rendered, send, tap};

fn step(handle: &Handle, shown: &wire::RoomShown, tag: &str) -> wire::RoomShown {
    last(send(handle, shown, tap(tag)))
}

fn change(
    handle: &Handle,
    shown: &wire::RoomShown,
    selector_id: &str,
    value: wire::room_change::Value,
) -> wire::RoomShown {
    let kind = wire::room_event::Kind::Change(wire::RoomChange {
        selector_id: selector_id.to_owned(),
        seq: 1,
        value: Some(value),
    });
    last(send(handle, shown, kind))
}

fn born(handle: &Handle, title: &str, date: &str) -> String {
    let person = command(handle, "person.add", json!({ "title": title }), title)["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    command(
        handle,
        "person.add_date",
        json!({ "id": person, "date": date, "kind": "birthday" }),
        &format!("born-{title}"),
    );
    person
}

fn chosen(handle: &Handle) -> Rule {
    read(handle, &reads::BIRTHDAY_ALERT, &Args::new())
        .into_iter()
        .next()
        .unwrap_or_default()
}

fn left_out(handle: &Handle, person: &str) -> bool {
    !read(
        handle,
        &reads::BIRTHDAY_LEFT_OUT,
        &Args::new().text("person", person),
    )
    .is_empty()
}

#[test]
fn the_sheet_keeps_its_choice_on_done_with_one_undo() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "birthdays");
    let mut people = Vec::new();
    for month in 1..=6 {
        people.push(born(
            &handle,
            &format!("P{month}"),
            &format!("--{month:02}-15"),
        ));
    }
    let page = open(&handle, "people");
    let sheet = step(&handle, &page, "more/birthdays");
    let drawn = rendered(&sheet);
    assert!(
        drawn.contains("Remind me of every birthday") && drawn.contains("6 people have one"),
        "{drawn}"
    );
    assert!(!drawn.contains("Coming up"), "nothing more while it is off");

    let sheet = step(&handle, &sheet, "birthdays/every");
    let drawn = rendered(&sheet);
    for said in ["On the day", "And before", "Coming up", "Show all 6"] {
        assert!(drawn.contains(said), "{said}: {drawn}");
    }
    let shown = people
        .iter()
        .filter(|id| drawn.contains(&format!("#birthdays/{id}")))
        .count();
    assert_eq!(shown, 4);
    let sheet = step(&handle, &sheet, "birthdays/all");
    let drawn = rendered(&sheet);
    assert!(
        people
            .iter()
            .all(|id| drawn.contains(&format!("#birthdays/{id}"))),
        "{drawn}"
    );
    let sheet = change(
        &handle,
        &sheet,
        "field/birthdays_at",
        wire::room_change::Value::Moment("08:30".to_owned()),
    );
    let sheet = change(
        &handle,
        &sheet,
        "field/birthdays_before/choice",
        wire::room_change::Value::Option("7".to_owned()),
    );
    let sheet = step(&handle, &sheet, &format!("birthdays/{}", people[1]));
    assert!(rendered(&sheet).contains("08:30"));
    assert_eq!(chosen(&handle), Rule::default(), "nothing before Done");

    let page = step(&handle, &sheet, "form/save");
    assert_eq!(
        chosen(&handle),
        Rule {
            on: true,
            minute: 510,
            before_days: Some(7)
        }
    );
    assert!(left_out(&handle, &people[1]) && !left_out(&handle, &people[0]));
    send(&handle, &page, tap("status/undo"));
    assert!(!chosen(&handle).on && !left_out(&handle, &people[1]));

    command(
        &handle,
        "person.set_birthday_alerts",
        json!({ "on": true, "minute": 510, "before_days": 7, "people": [] }),
        "again",
    );
    let calendar = rendered(&push(&handle, "calendar/new-alerts"));
    assert!(
        calendar.contains("On the day, 08:30 and 1 more"),
        "{calendar}"
    );
}

#[test]
fn a_persons_page_says_the_choice_covers_them_and_can_leave_them_out() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "birthdays-page");
    let ada = born(&handle, "Ada", "1990-06-15");
    let mia = born(&handle, "Mia", "--06-16");
    let own = read(&handle, &reads::DATES, &Args::new().text("person", &mia));
    command(
        &handle,
        "reminder.add",
        json!({ "entity_id": mia, "date_id": own[0].id, "offset_min": 0 }),
        "own",
    );
    assert!(rendered(&open(&handle, &format!("person/{ada}"))).contains("Remind me"));
    command(
        &handle,
        "person.set_birthday_alerts",
        json!({ "on": true, "minute": 540, "before_days": null, "people": [] }),
        "every",
    );
    let sheet = push(&handle, "people/birthdays");
    assert!(rendered(&sheet).contains("Own reminder"));

    let date = &read(&handle, &reads::DATES, &Args::new().text("person", &ada))[0].id;
    let page = open(&handle, &format!("person/{ada}"));
    assert!(rendered(&page).contains("Reminder on"));
    let page = step(&handle, &page, &format!("date/{date}/remind"));
    assert!(left_out(&handle, &ada) && !rendered(&page).contains("Reminder on"));
    let page = step(&handle, &page, "status/undo");
    assert!(!left_out(&handle, &ada) && rendered(&page).contains("Reminder on"));
}
