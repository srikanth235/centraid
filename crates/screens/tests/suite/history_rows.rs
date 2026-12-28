use std::sync::Arc;

use centraid_core::Handle;
use centraid_domain::apps::entity::EARLIER_VERSIONS;
use centraid_domain::read::Args;
use centraid_vault::clock::FixedClock;
use serde_json::{Value, json};

use crate::promise_support::{
    A_SITTING, clock, command, phone_at, push, read, rendered, send, tap,
};

struct Phone {
    _dir: tempfile::TempDir,
    clock: Arc<FixedClock>,
    handle: Handle,
    saves: std::cell::Cell<u32>,
}

impl Phone {
    fn new(ids: &str) -> Self {
        let dir = tempfile::tempdir().expect("dir");
        let clock = clock();
        let handle = phone_at(dir.path(), ids, clock.clone());
        Self {
            _dir: dir,
            clock,
            handle,
            saves: std::cell::Cell::new(0),
        }
    }

    fn save(&self, name: &str, input: Value) -> Value {
        self.saves.set(self.saves.get() + 1);
        command(
            &self.handle,
            name,
            input,
            &format!("save-{}", self.saves.get()),
        )
    }

    fn made(&self, name: &str, input: Value) -> String {
        self.save(name, input)["id"]
            .as_str()
            .expect("an id")
            .to_owned()
    }

    fn history(&self, key: &str) -> Vec<String> {
        rendered(&push(&self.handle, &format!("{key}/versions")))
            .lines()
            .filter(|line| line.contains("#version/"))
            .map(|line| {
                let words = line.split_once("#version/").expect("a row").1;
                words.split('"').nth(1).unwrap_or_default().to_owned()
            })
            .collect()
    }

    fn told(&self, key: &str, name: &str, input: Value) -> String {
        self.clock.advance_ms(A_SITTING);
        self.save(name, input);
        self.history(key).remove(0)
    }
}

#[test]
fn edits_no_more_than_ten_minutes_apart_are_one_version_and_a_longer_gap_starts_another() {
    let phone = Phone::new("sitting");
    let event = phone.made(
        "event.propose",
        json!({ "title": "Checkup", "starts": "2026-12-01T09:00", "timing": "floating" }),
    );
    let key = format!("calendar/event/{event}");
    phone.clock.advance_ms(A_SITTING);
    phone.save("event.edit", json!({ "id": event, "title": "Dentist" }));
    phone.clock.advance_ms(A_SITTING);
    phone.save(
        "event.edit",
        json!({ "id": event, "starts": "2026-12-01T11:00", "timing": "floating" }),
    );
    phone.clock.advance_ms(A_SITTING - 120_000);
    phone.save(
        "event.edit",
        json!({ "id": event, "location": "Hill Road" }),
    );

    assert_eq!(
        phone.history(&key),
        [
            "Changed the time, added a place",
            "Renamed from “Checkup”",
            "Added the event",
        ]
    );

    let sitting_began_from = read(
        &phone.handle,
        &EARLIER_VERSIONS,
        &Args::new().text("id", &event),
    )[1]
    .seq;
    let preview = push(
        &phone.handle,
        &format!("{key}/versions/{sitting_began_from}"),
    );
    phone.clock.advance_ms(A_SITTING);
    send(&phone.handle, &preview, tap("version/restore"));
    assert_eq!(
        phone.history(&key)[0],
        "Changed the time, removed the place"
    );
}

#[test]
fn a_row_names_what_changed_and_never_the_value() {
    let phone = Phone::new("named");
    let event = phone.made(
        "event.propose",
        json!({ "title": "Dentist", "starts": "2026-12-01T09:00", "timing": "floating",
                "location": "Hill Road" }),
    );
    let key = format!("calendar/event/{event}");
    for (input, line) in [
        (
            json!({ "id": event, "starts": "2026-12-01T11:00", "timing": "floating",
                    "location": "Lake View" }),
            "Changed the time and place",
        ),
        (
            json!({ "id": event, "starts": "2026-12-04T11:00", "timing": "floating" }),
            "Changed the date",
        ),
        (
            json!({ "id": event, "description": "Bring the card" }),
            "Added notes",
        ),
        (
            json!({ "id": event, "rule": "FREQ=MONTHLY" }),
            "Added a repeat",
        ),
    ] {
        assert_eq!(phone.told(&key, "event.edit", input), line);
    }

    let list = phone.made(
        "container.create",
        json!({ "kind": "task_list", "title": "Home" }),
    );
    let task = phone.made("task.add", json!({ "title": "Pay rent" }));
    let key = format!("reminders/task/{task}");
    for (name, input, line) in [
        (
            "task.edit",
            json!({ "id": task, "due": "2026-12-03" }),
            "Added a date",
        ),
        (
            "task.edit",
            json!({ "id": task, "due": "2026-12-03T09:00", "reminders": [0] }),
            "Changed the time, added an alert",
        ),
        (
            "task.edit",
            json!({ "id": task, "reminders": [0, 60] }),
            "Added an alert",
        ),
        (
            "entity.move",
            json!({ "id": task, "parent": list }),
            "Moved to a list",
        ),
        ("task.complete", json!({ "id": task }), "Completed"),
    ] {
        assert_eq!(phone.told(&key, name, input), line);
    }

    let person = phone.made("person.add", json!({ "title": "Ana Lind" }));
    let key = format!("person/{person}");
    let work = phone.save(
        "person.save_contact_point",
        json!({ "id": person, "kind": "phone", "value": "555 0100" }),
    )["point_id"]
        .clone();
    for (name, input, line) in [
        (
            "person.save_contact_point",
            json!({ "id": person, "point_id": work, "kind": "phone", "value": "555 0199" }),
            "Changed the phone number",
        ),
        (
            "person.save_contact_point",
            json!({ "id": person, "kind": "email", "value": "ana@example.com" }),
            "Added an email",
        ),
        (
            "person.edit",
            json!({ "id": person, "org": "Lind and Sons", "title": "Ana Berg" }),
            "Renamed from “Ana Lind”, added an organization",
        ),
    ] {
        assert_eq!(phone.told(&key, name, input), line);
    }
}

#[test]
fn the_version_page_marks_what_is_different_now() {
    let phone = Phone::new("marks");
    let task = phone.made(
        "task.add",
        json!({ "title": "Pay rent", "due": "2026-12-03", "description": "By transfer" }),
    );
    phone.clock.advance_ms(A_SITTING);
    phone.save("task.edit", json!({ "id": task, "description": "By card" }));
    let page = rendered(&push(
        &phone.handle,
        &format!("reminders/task/{task}/versions/1"),
    ));
    assert!(
        page.contains("By transfer") && page.contains("Now By card"),
        "{page}"
    );
}

#[test]
fn a_notes_first_version_says_nothing_about_a_version_before_it() {
    let phone = Phone::new("first-version");
    let note = phone.made(
        "note.create",
        json!({ "title": "Trip", "body": "Out on the 11th", "format": "plain" }),
    );
    let key = format!("notes/note/{note}");
    phone.clock.advance_ms(A_SITTING);
    phone.save(
        "note.edit",
        json!({ "id": note, "title": "Trip", "body": "Out on the 12th" }),
    );
    let first = read(
        &phone.handle,
        &EARLIER_VERSIONS,
        &Args::new().text("id", &note),
    )[0]
    .seq;
    let page = |which: &str| rendered(&push(&phone.handle, &format!("{key}/versions/{which}")));
    let marks = "Changes since the version before";
    assert!(page("current").contains(marks), "{}", page("current"));
    let first = page(&first.to_string());
    assert!(first.contains("11th") && !first.contains(marks), "{first}");
}

#[test]
fn notes_history_and_the_open_version_change_day_without_another_edit() {
    use centraid_api_proto::core_v1 as wire;
    let phone = Phone::new("versions-midnight");
    let note = phone.made("note.create", json!({"title":"Balcony","body":"Start"}));
    phone.clock.advance_ms(A_SITTING);
    phone.save("note.edit", json!({"id":note,"body":"Basil"}));
    let key = format!("notes/note/{note}/versions");
    let tick = |page: &wire::RoomShown| {
        send(
            &phone.handle,
            page,
            wire::room_event::Kind::Minute(wire::RoomMinute {}),
        )
    };
    for path in [&key, &format!("{key}/current")] {
        let page = push(&phone.handle, path);
        assert!(rendered(&page).contains("Today"));
        assert!(page.room.as_ref().expect("room").tells_time);
        assert!(tick(&page).shown.is_empty());
        phone.clock.advance_days(1);
        let next = crate::promise_support::last(tick(&page));
        assert_eq!(next.instance, page.instance);
        assert_eq!(
            rendered(&next),
            rendered(&page).replace("Today", "Yesterday")
        );
        assert!(tick(&next).shown.is_empty());
        phone.clock.set_ms(crate::promise_support::NOW + A_SITTING);
    }
}

#[test]
fn a_history_longer_than_fifty_keeps_the_current_state_and_fifty_earlier_versions() {
    let phone = Phone::new("long-history");
    let note = phone.made("note.create", json!({"title":"Harbour","body":"Before"}));
    // Ordinary edits can be compacted by the idle worker while the fixture is being built.
    // Explicitly kept drafts guarantee more than a page even after that pass.
    for i in 1..=51 {
        phone.clock.advance_ms(A_SITTING);
        let kept = phone.save(
            "history.keep_version",
            json!({"id":note,"fields":{"note.body":format!("Draft {i}")}}),
        );
        assert_eq!(kept["kept"], true);
    }
    for i in 1..=56 {
        phone.clock.advance_ms(A_SITTING);
        phone.save("note.edit", json!({"id":note,"body":format!("Entry {i}")}));
    }
    phone
        .handle
        .with_vault(|vault| Ok(vault.compact_revisions(1)?))
        .expect("compact older revisions before opening History");
    let key = format!("notes/note/{note}");
    let history = rendered(&push(&phone.handle, &format!("{key}/versions")));
    assert_eq!(history.matches("row #version/").count(), 51);
    assert!(history.contains("#version/current"));
    let recent = read(
        &phone.handle,
        &EARLIER_VERSIONS,
        &Args::new().text("id", &note),
    );
    assert_eq!(recent.len(), 50);
    for row in recent {
        assert!(history.contains(&format!("#version/{} ", row.seq)));
    }
}
