//! Editing a person is a structured form: Cancel and Save, Save off until something changed,
//! nothing written before Save, and one "Discard changes?" sheet when closed with changes.

use centraid_domain::apps::entity as entity_reads;
use centraid_domain::read::Args;
use serde_json::json;

use super::promise_support::{command, last, open, phone, read, rendered, send, tap, text_change};

#[test]
fn editing_a_person_saves_only_on_save_and_asks_before_discarding() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "person-edit");
    let id = command(
        &handle,
        "person.add",
        json!({ "title": "Priya Nair" }),
        "add-priya",
    )["id"]
        .as_str()
        .expect("the new person's id")
        .to_owned();
    let head = || {
        read(
            &handle,
            &entity_reads::REVISION_HEAD,
            &Args::new().text("id", &id),
        )[0]
        .seq
    };
    let before = head();

    let form = open(&handle, &format!("person/{id}/edit"));
    let text = rendered(&form);
    assert!(
        text.contains("explicit save=\"Save\"") && text.contains("cancel=\"Cancel\""),
        "{text}"
    );
    assert!(text.contains("save_disabled"), "{text}");
    assert!(!text.contains("\"Done\""), "{text}");

    let changed = last(send(
        &handle,
        &form,
        text_change("field/name", 1, "Priya Nair-Rao"),
    ));
    let text = rendered(&changed);
    assert!(
        !text.contains("save_disabled") && text.contains("dirty"),
        "{text}"
    );
    assert_eq!(head(), before, "typing writes nothing before Save");

    let sheet = last(send(&handle, &changed, tap("form/cancel")));
    assert!(
        rendered(&sheet).contains("Discard changes?"),
        "{}",
        rendered(&sheet)
    );
    send(&handle, &sheet, tap("confirm/yes"));
    assert_eq!(head(), before, "a discarded edit writes nothing");

    let form = open(&handle, &format!("person/{id}/edit"));
    let changed = last(send(
        &handle,
        &form,
        text_change("field/name", 1, "Priya Nair-Rao"),
    ));
    send(&handle, &changed, tap("form/save"));
    assert!(head() > before, "Save writes the edit");
}

#[test]
fn people_pickers_page_everyone_and_tick_every_existing_member() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "person-pickers");
    let list = command(
        &handle,
        "container.create",
        json!({"kind": "list", "title": "Friends"}),
        "friends",
    )["id"]
        .as_str()
        .expect("list")
        .to_owned();
    let mut people = Vec::new();
    for index in 0..102 {
        let title = format!("Person {index:03}");
        let person = command(
            &handle,
            "person.add",
            json!({"title": title}),
            &format!("person-{index}"),
        )["id"]
            .as_str()
            .expect("person")
            .to_owned();
        if index < 51 {
            command(
                &handle,
                "edge.add",
                json!({"from": list, "rel": "contains", "to": person}),
                &format!("member-{index}"),
            );
        }
        people.push(person);
    }

    let merge = open(&handle, &format!("person/{}/merge", people[0]));
    assert!(!rendered(&merge).contains("Person 090"));
    let merged = rendered(&last(send(&handle, &merge, tap("section/people/next"))));
    assert!(merged.contains("Person 090"));
    assert!(!merged.contains(&format!("pick/{}", people[0])));

    let add = open(&handle, &format!("people/list/{list}/add"));
    assert!(!rendered(&add).contains("Person 101"));
    let more = last(send(&handle, &add, tap("section/people/next")));
    let choices = rendered(&last(send(&handle, &more, tap("section/people/next/1"))));
    assert!(choices.contains("Person 051") && choices.contains("Person 101"));
    for (index, person) in people.iter().enumerate() {
        let row = choices
            .lines()
            .find(|line| line.contains(&format!("pick/{person}")))
            .expect("the person's row");
        assert_eq!(row.contains("selected"), index < 51, "{row}");
    }
}

#[test]
fn a_starred_person_is_read_with_the_second_line_then_starred() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = super::room_support::phone(dir.path(), "starred-row");
    let id = super::room_support::command(
        &handle,
        "person.add",
        serde_json::json!({ "title": "Ana Díaz", "role": "Neighbour" }),
        "ana",
    )["id"]
        .clone();
    super::room_support::command(
        &handle,
        "flag.set",
        serde_json::json!({ "flag": "starred", "ids": [id] }),
        "star",
    );
    let drawn = super::room_support::text(&super::room_support::open(&handle, "people", true));
    assert!(
        drawn.contains("a11y=\"Ana Díaz, Neighbour, Starred\""),
        "{drawn}"
    );
}

#[test]
fn an_empty_contact_value_says_what_goes_there() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = super::room_support::phone(dir.path(), "person-contact-hint");
    let page = super::room_support::open(&handle, "people/new", false);
    let added = super::room_support::tap(&handle, page.instance, "repeat/contacts/add");
    let rendered = super::room_support::text(added.shown.last().expect("the form"));
    assert!(
        rendered.contains("hint=\"Phone, email or link\""),
        "{rendered}"
    );
}
