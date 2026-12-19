use serde_json::json;

use super::promise_support::{command, open, phone, rendered};

#[test]
fn logging_a_touch_by_the_seeded_key_adds_no_second_met_up() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "touch-kinds");
    let person = command(
        &handle,
        "person.add",
        json!({ "title": "Leo Park" }),
        "person",
    )["id"]
        .as_str()
        .expect("person id")
        .to_owned();
    command(
        &handle,
        "touch.log",
        json!({ "people": [person], "kind": "met-up", "notes": "climbing" }),
        "touch",
    );

    let sheet = rendered(&open(&handle, &format!("person/{person}/touch-kind")));
    assert_eq!(sheet.matches("Met up").count(), 1, "{sheet}");
    assert!(!sheet.contains("\"met-up\""), "{sheet}");
}

#[test]
fn a_person_page_marks_log_a_touch_primary_and_the_reach_keys_tonal() {
    use centraid_api_proto::core_v1 as wire;

    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "reach-keys");
    let person = command(
        &handle,
        "person.add",
        json!({ "title": "Leo Park" }),
        "person",
    )["id"]
        .as_str()
        .expect("person id")
        .to_owned();
    command(
        &handle,
        "person.save_contact_point",
        json!({ "id": person, "kind": "phone", "value": "+44 20 7946 0000" }),
        "point",
    );

    let shown = open(&handle, &format!("person/{person}"));
    let room = shown.room.as_ref().expect("room");
    let Some(wire::room::State::Ready(ready)) = &room.state else {
        panic!("the person page is ready");
    };
    let keys = ready
        .blocks
        .iter()
        .find_map(|block| match &block.kind {
            Some(wire::room_block::Kind::Actions(actions)) if actions.round => Some(actions),
            _ => None,
        })
        .expect("the round keys");
    let labels: Vec<_> = keys.actions.iter().map(|a| a.label.as_str()).collect();
    assert_eq!(labels, ["Message", "Call", "Log a touch"]);
    assert!(keys.actions[..2].iter().all(|a| a.tonal && !a.primary));
    let log = keys.actions.last().expect("log a touch");
    assert!(log.primary && !log.tonal);
}
