use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use centraid_domain::apps::{people, reminders};
use centraid_domain::read::Args;
use serde_json::json;

use super::promise_support::{call, command, last, open, phone, push, read, rendered, send, tap};

fn added(handle: &Handle, name: &str, input: serde_json::Value, key: &str) -> String {
    command(handle, name, input, key)["id"]
        .as_str()
        .expect("an id")
        .to_owned()
}

fn person(handle: &Handle, name: &str) -> String {
    added(handle, "person.add", json!({ "title": name }), name)
}

fn point(handle: &Handle, person: &str, kind: &str, label: Option<&str>, value: &str) {
    command(
        handle,
        "person.save_contact_point",
        json!({ "id": person, "kind": kind, "label": label, "value": value }),
        value,
    );
}

fn on_phone(handle: &Handle, key: &str, platform: &str, cannot_open: &[&str]) -> wire::RoomShown {
    last(call(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: key.to_owned(),
            tab: "home".to_owned(),
            root: true,
            platform: platform.to_owned(),
            cannot_open: cannot_open.iter().map(|each| (*each).to_owned()).collect(),
            ..Default::default()
        }),
    ))
}

fn lines(shown: &wire::RoomShown) -> Vec<wire::RoomFact> {
    fn walk(blocks: &[wire::RoomBlock], out: &mut Vec<wire::RoomFact>) {
        for block in blocks {
            match &block.kind {
                Some(wire::room_block::Kind::Facts(facts)) => out.extend(facts.facts.clone()),
                Some(wire::room_block::Kind::Section(section)) => walk(&section.blocks, out),
                _ => {}
            }
        }
    }
    let Some(wire::room::State::Ready(ready)) = &shown.room.as_ref().expect("a room").state else {
        panic!("the page is ready");
    };
    let mut out = Vec::new();
    walk(&ready.blocks, &mut out);
    out
}

fn line(shown: &wire::RoomShown, value: &str) -> wire::RoomFact {
    lines(shown)
        .into_iter()
        .find(|line| line.value == value)
        .unwrap_or_else(|| panic!("no line {value}: {}", rendered(shown)))
}

fn opened(handle: &Handle, shown: &wire::RoomShown, selector: &str) -> String {
    let answer = send(handle, shown, tap(selector));
    match answer
        .effects
        .first()
        .and_then(|effect| effect.kind.clone())
    {
        Some(wire::shell_effect::Kind::OpenUrl(open)) => open.url,
        Some(wire::shell_effect::Kind::ClipboardCopy(copy)) => format!("copied {}", copy.text),
        other => panic!("not an opened link: {other:?}"),
    }
}

fn menu(line: &wire::RoomFact) -> Vec<(String, String)> {
    line.menu
        .iter()
        .flat_map(|menu| &menu.sections)
        .flat_map(|section| &section.items)
        .map(|item| (item.label.clone(), item.selector_id.clone()))
        .collect()
}

#[test]
fn a_tap_on_a_line_uses_it_and_its_keys_say_what_they_do() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "ways");
    let ada = person(&handle, "Ada Lindell");
    point(&handle, &ada, "phone", Some("mobile"), "+44 20 7946 0000");
    point(&handle, &ada, "phone", Some("work"), "+44 20 7946 0118");
    point(&handle, &ada, "email", Some("work"), "ada@example.com");
    point(
        &handle,
        &ada,
        "address",
        Some("home"),
        "12 Crescent Rd, London",
    );
    point(&handle, &ada, "url", None, "adalindell.example");
    point(&handle, &ada, "handle", None, "@ada");

    let page = on_phone(&handle, &format!("person/{ada}"), "ios", &[]);
    for (value, label, keys, url) in [
        (
            "+44 20 7946 0118",
            "Work",
            vec!["Message work", "Call work"],
            "tel:+442079460118",
        ),
        (
            "ada@example.com",
            "Work email",
            vec!["Email work"],
            "mailto:ada@example.com",
        ),
        (
            "12 Crescent Rd, London",
            "Home",
            vec!["Directions to home"],
            "https://maps.apple.com/?daddr=12%20Crescent%20Rd%2C%20London",
        ),
        (
            "adalindell.example",
            "Website",
            vec!["Open website"],
            "https://adalindell.example",
        ),
        ("@ada", "Handle", vec![], "copied @ada"),
    ] {
        let line = line(&page, value);
        assert!(line.label.starts_with(label), "{line:?}");
        let said: Vec<_> = line.keys.iter().map(|key| key.label.as_str()).collect();
        assert_eq!(said, keys, "{value}");
        assert_eq!(opened(&handle, &page, &line.open_selector_id), url);
        if let Some(last_key) = line.keys.last() {
            assert_eq!(opened(&handle, &page, &last_key.selector_id), url);
        }
        assert!(line.copy_selector_id.is_empty(), "copy is in the menu");
        let (copy, selector) = &menu(&line)[0];
        assert_eq!(copy, "Copy");
        assert_eq!(opened(&handle, &page, selector), format!("copied {value}"));
    }
    let message = line(&page, "+44 20 7946 0118").keys[0].selector_id.clone();
    assert_eq!(opened(&handle, &page, &message), "sms:+442079460118");
}

#[test]
fn a_phone_that_cannot_call_or_write_offers_neither() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "ways-cannot");
    let ada = person(&handle, "Ada Lindell");
    point(&handle, &ada, "phone", Some("mobile"), "+44 20 7946 0000");
    point(&handle, &ada, "email", None, "ada@example.com");
    let key = format!("person/{ada}");

    let page = on_phone(&handle, &key, "ios", &["tel"]);
    let number = line(&page, "+44 20 7946 0000");
    assert_eq!(number.keys.len(), 1);
    assert_eq!(
        opened(&handle, &page, &number.open_selector_id),
        "sms:+442079460000"
    );
    assert!(!rendered(&page).contains("#reach/call"));

    let page = on_phone(&handle, &key, "ios", &["tel", "sms", "mailto"]);
    for value in ["+44 20 7946 0000", "ada@example.com"] {
        let line = line(&page, value);
        assert!(line.keys.is_empty(), "{line:?}");
        assert_eq!(
            opened(&handle, &page, &line.open_selector_id),
            format!("copied {value}")
        );
    }
    assert!(!rendered(&page).contains("#reach/message"));
    assert!(!rendered(&page).contains("#reach/mail"));
}

#[test]
fn holding_a_line_makes_it_the_preferred_one_with_one_undo() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "ways-prefer");
    let ada = person(&handle, "Ada Lindell");
    point(&handle, &ada, "phone", Some("mobile"), "+44 20 7946 0000");
    point(&handle, &ada, "phone", Some("work"), "+44 20 7946 0118");
    point(&handle, &ada, "email", None, "ada@example.com");
    let page = open(&handle, &format!("person/{ada}"));
    let words = |line: &wire::RoomFact| {
        menu(line)
            .into_iter()
            .map(|(label, _)| label)
            .collect::<Vec<_>>()
    };
    assert_eq!(words(&line(&page, "ada@example.com")), ["Copy"]);
    let work = line(&page, "+44 20 7946 0118");
    assert_eq!(words(&work), ["Copy", "Make preferred"]);
    let before: Vec<_> = lines(&page).into_iter().map(|line| line.label).collect();

    let page = last(send(&handle, &page, tap(&menu(&work)[1].1)));
    let first = lines(&page).remove(0);
    assert_eq!(first.label, "Work · preferred");
    assert_eq!(words(&first), ["Copy"]);
    assert_eq!(
        opened(&handle, &page, "reach/call"),
        "tel:+442079460118",
        "the large key uses the preferred number"
    );

    let page = last(send(&handle, &page, tap("status/undo")));
    let after: Vec<_> = lines(&page).into_iter().map(|line| line.label).collect();
    assert_eq!(after, before);
}

#[test]
fn a_birthday_says_the_age_it_brings_only_when_the_year_is_known() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "ways-birthday");
    for (name, date, value) in [
        ("Ada Lindell", "1987-06-14", "14 Jun, turns 40"),
        ("Leo Park", "--06-14", "14 Jun"),
    ] {
        let id = person(&handle, name);
        command(
            &handle,
            "person.add_date",
            json!({ "id": id, "kind": "birthday", "date": date }),
            name,
        );
        let page = open(&handle, &format!("person/{id}"));
        let birthday = line(&page, value);
        assert_eq!(birthday.label, "Birthday");
        assert_eq!(birthday.note, "Remind me");
        assert_eq!(birthday.keys[0].label, "Add a gift reminder");
        let page = last(send(&handle, &page, tap(&birthday.open_selector_id)));
        assert_eq!(line(&page, value).note, "Reminder on");
        assert_eq!(menu(&line(&page, value))[0].0, "Remove reminder");
    }
}

#[test]
fn a_gift_reminder_opens_filled_in_and_is_linked_to_the_person_once_saved() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "ways-gift");
    let id = person(&handle, "Wednesday Frost");
    command(
        &handle,
        "person.add_date",
        json!({ "id": id, "kind": "birthday", "date": "1987-06-14" }),
        "birthday",
    );
    let page = open(&handle, &format!("person/{id}"));
    let gift = line(&page, "14 Jun, turns 40").keys[0].selector_id.clone();
    let form = last(send(&handle, &page, tap(&gift)));
    let text = rendered(&form);
    assert!(text.contains("Gift for Wednesday Frost"), "{text}");
    assert!(text.contains("2027-06-07T09:00"), "{text}");
    let tasks = || read(&handle, &reminders::INBOX, &Args::new());
    assert!(tasks().is_empty(), "nothing is saved before Save");

    let saved = last(send(&handle, &form, tap("form/save")));
    assert_eq!(tasks()[0].title, "Gift for Wednesday Frost");
    assert!(
        rendered(&saved).contains("Gift for Wednesday Frost"),
        "the person's page shows what is linked to them: {}",
        rendered(&saved)
    );
    let page = last(send(&handle, &saved, tap("status/undo")));
    assert!(!rendered(&page).contains("Gift for Wednesday Frost"));
}

#[test]
fn a_gift_reminder_leaves_the_reminder_being_written_alone() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "ways-gift-draft");
    let id = person(&handle, "Ada Lindell");
    let date = added(
        &handle,
        "person.add_date",
        json!({ "id": id, "kind": "birthday", "date": "--06-14" }),
        "birthday",
    );
    let writing = open(&handle, "reminders/new");
    send(
        &handle,
        &writing,
        super::promise_support::text_change("field/title", 1, "Water the ferns"),
    );
    let gift = push(&handle, &format!("reminders/new/gift/{id}/{date}"));
    assert!(!rendered(&gift).contains("Water the ferns"));
    send(&handle, &gift, tap("form/cancel"));
    assert!(rendered(&open(&handle, "reminders/new")).contains("Water the ferns"));
}

#[test]
fn a_tap_on_the_members_own_card_copies() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "ways-own");
    let me = read(&handle, &people::SELF_ID, &Args::new()).remove(0).0;
    point(&handle, &me, "phone", Some("mobile"), "+44 20 7946 0000");
    let page = open(&handle, &format!("person/{me}"));
    let own = line(&page, "+44 20 7946 0000");
    assert!(own.keys.is_empty());
    assert_eq!(
        opened(&handle, &page, &own.open_selector_id),
        "copied +44 20 7946 0000"
    );
}
