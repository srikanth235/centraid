//! The "Log a touch" sheet offers each kind once, however the kind was first spelled.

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
