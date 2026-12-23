use centraid_api_proto::core_v1 as wire;
use serde_json::json;

use crate::promise_support::{command, phone, push};

fn fields(shown: &wire::RoomShown) -> Vec<wire::RoomField> {
    fn walk(blocks: &[wire::RoomBlock], found: &mut Vec<wire::RoomField>) {
        for block in blocks {
            match &block.kind {
                Some(wire::room_block::Kind::Form(form)) => found.extend(form.fields.clone()),
                Some(wire::room_block::Kind::Section(section)) => walk(&section.blocks, found),
                _ => {}
            }
        }
    }
    let Some(wire::room::State::Ready(ready)) =
        shown.room.as_ref().and_then(|room| room.state.as_ref())
    else {
        panic!("not ready: {shown:?}");
    };
    let mut found = Vec::new();
    walk(&ready.blocks, &mut found);
    found
}

fn typed(field: &wire::RoomField) -> bool {
    matches!(
        field.input,
        Some(wire::room_field::Input::Text(_) | wire::room_field::Input::Money(_))
    )
}

#[test]
fn a_form_for_something_new_opens_in_its_first_text_field_and_an_edit_opens_in_none() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "ready-to-type");
    let made = |name: &str, input: serde_json::Value| -> String {
        command(&handle, name, input, name)["id"]
            .as_str()
            .expect("an id")
            .to_owned()
    };
    let account = made(
        "account.add",
        json!({ "title": "Checking", "type": "checking", "currency": "USD" }),
    );
    let person = made("person.add", json!({ "title": "Ana" }));
    let task = made("task.add", json!({ "title": "Rent" }));
    let event = made(
        "event.propose",
        json!({ "title": "Dentist", "starts": "2026-12-01T09:00", "timing": "floating" }),
    );
    for route in [
        "calendar/new",
        "calendar/calendars/new",
        "reminders/lists/new",
        "notes/notebooks/new",
        "notes/new/journal/2026-11-26",
        "docs/folders/new",
        "docs/new-text",
        "health/workouts/new",
        "health/reading/new",
        "photos/albums/new",
        "photos/places/new",
        "people/new",
        "people/lists/new",
        "money/new",
        "money/account/new",
        "money/rules/new",
        "money/categories/new",
    ] {
        let fields = fields(&push(&handle, route));
        let first = fields.iter().position(typed).expect("a text field");
        for (at, field) in fields.iter().enumerate() {
            assert_eq!(field.focused, at == first, "{route} {}", field.label);
            if field.required && typed(field) {
                assert!(
                    field.hint == "Required"
                        || matches!(field.input, Some(wire::room_field::Input::Money(_))),
                    "{route} {} {}",
                    field.label,
                    field.hint
                );
            }
        }
    }
    for route in [
        format!("calendar/event/{event}/edit"),
        format!("reminders/task/{task}/edit"),
        format!("person/{person}/edit"),
        format!("money/account/{account}/edit"),
    ] {
        let fields = fields(&push(&handle, &route));
        assert!(fields.iter().any(typed), "{route}");
        assert!(fields.iter().all(|field| !field.focused), "{route}");
    }
}
