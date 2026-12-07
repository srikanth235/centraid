//! Locker finds logins that share a password only while open, says nothing when none do, never
//! judges a generated password, and compares each password once per session.

use centraid_core::Handle;
use centraid_core::rooms::RoomCtx as _;
use serde_json::json;

use super::room_support::{add_login, command, first, open, phone, tap, text};
use centraid_vault::commands::locker::field_id_of;

const A: &str = "019a7711-4444-7444-8444-00000000000a";
const B: &str = "019a7711-4444-7444-8444-00000000000b";
const C: &str = "019a7711-4444-7444-8444-00000000000c";

fn add(handle: &Handle, item: &str, title: &str, password: &str) {
    add_login(
        handle,
        item,
        title,
        &field_id_of(item, "password"),
        password,
    );
}

fn locker_home(handle: &Handle) -> centraid_api_proto::core_v1::RoomShown {
    open(handle, "locker", true)
}

#[test]
fn logins_sharing_a_password_are_found_only_while_open_and_none_is_not_announced() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path(), "locker-shared");
    assert!(
        handle.locker_shared_password_items().is_err(),
        "a locked Locker compares nothing"
    );
    handle.locker_unlock().expect("unlock");

    add(&handle, A, "Bank", "same-password-1");
    add(&handle, C, "Mail", "another-password-2");
    assert!(handle.locker_shared_password_items().unwrap().is_empty());
    assert!(
        !text(&locker_home(&handle)).contains("share a password"),
        "no all-clear and no row when none share"
    );

    add(&handle, B, "Forum", "same-password-1");
    let mut shared = handle.locker_shared_password_items().unwrap();
    shared.sort();
    assert_eq!(shared, [A, B]);

    let home = locker_home(&handle);
    assert!(
        text(&home).contains("2 logins share a password"),
        "{}",
        text(&home)
    );
    let filtered = text(&first(tap(&handle, home.instance, "row/shared")));
    assert!(
        filtered.contains("Bank") && filtered.contains("Forum"),
        "{filtered}"
    );
    assert!(!filtered.contains("Mail"), "{filtered}");

    handle.locker_lock().expect("lock");
    assert!(handle.locker_shared_password_items().is_err());
}

#[test]
fn the_editor_draws_a_password_of_the_chosen_length_and_never_judges_it() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path(), "locker-generator");
    handle.locker_unlock().expect("unlock");
    let editor = open(&handle, "locker/new", true);
    let before = text(&editor);
    assert!(before.contains("Generate a password"), "{before}");
    assert!(!before.contains("Generated password"), "{before}");

    let shown = text(&first(tap(&handle, editor.instance, "gen/make")));
    let line = shown
        .lines()
        .find(|line| line.contains("Generated password"))
        .unwrap_or_else(|| panic!("{shown}"));
    let value = line.rsplit('"').nth(1).expect("the value is quoted");
    assert_eq!(value.chars().count(), 20, "{line}");
    for verdict in ["strong", "weak", "strength", "secure password"] {
        assert!(
            !shown.to_lowercase().contains(verdict),
            "{verdict}: {shown}"
        );
    }
}

#[test]
fn the_comparison_runs_once_per_session_and_again_only_when_a_password_or_the_item_set_changes() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path(), "locker-comparison");
    handle.locker_unlock().expect("unlock");
    add(&handle, A, "Bank", "same-password-1");
    add(&handle, B, "Forum", "same-password-1");
    add(&handle, C, "Mail", "another-password-2");

    locker_home(&handle);
    assert_eq!(
        handle.locker_password_opens(),
        3,
        "the first build opens each password once"
    );
    locker_home(&handle);
    locker_home(&handle);
    assert_eq!(
        handle.locker_password_opens(),
        3,
        "later builds open nothing"
    );

    let field = field_id_of(C, "password");
    let (ciphertext, key_id) = handle
        .locker_seal_field(&field, "same-password-1")
        .expect("seal");
    command(
        &handle,
        "locker.edit_item",
        json!({
            "item_id": C,
            "fields": [{
                "field_id": field,
                "field_key": "password",
                "value": ciphertext,
                "key_id": key_id,
                "changed": true
            }]
        }),
        "edit-c",
    );
    assert!(text(&locker_home(&handle)).contains("3 logins share a password"));
    assert_eq!(
        handle.locker_password_opens(),
        6,
        "an edit is one new comparison"
    );
    locker_home(&handle);
    assert_eq!(handle.locker_password_opens(), 6);

    command(&handle, "entity.trash", json!({ "id": C }), "trash-c");
    assert!(text(&locker_home(&handle)).contains("2 logins share a password"));
    assert_eq!(
        handle.locker_password_opens(),
        8,
        "an item leaving is one new comparison"
    );

    handle.locker_lock().expect("lock");
    handle.locker_unlock().expect("unlock again");
    locker_home(&handle);
    assert_eq!(
        handle.locker_password_opens(),
        10,
        "a relock drops the comparison"
    );
}
