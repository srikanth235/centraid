//! Ruling 29 at the layer that owns it: a draft the Core wrote is still there when the app is
//! killed and the Core opens again, it goes when the Core clears it (the call a Save and a
//! Discard make), a Locker draft is never kept, and a draft belongs to its vault.

use serde_json::json;

use crate::common;

fn draft(kind: &str, name: &str, saved_at: i64) -> String {
    json!({ "v": 1, "kind": kind, "fields": { "name": name }, "saved_at": saved_at }).to_string()
}

#[test]
fn a_draft_survives_the_core_being_dropped_and_reopened_and_goes_when_cleared() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("vault.db");
    let key = {
        let phone = common::phone(dir.path());
        let key = format!("draft.{}.notebook", phone.device_vault_id());
        phone
            .device()
            .expect("the device store opens")
            .put_core_owned(&key, &draft("notebook", "Field notebook", 100))
            .expect("the draft is kept");
        key
    };

    let phone = common::reopen(&path);
    let store = phone.device().expect("the device store opens again");
    let kept = store
        .get(&key)
        .expect("a read")
        .expect("the draft survived the kill");
    assert!(kept.contains("Field notebook"), "{kept}");

    store
        .delete_core_owned(&key)
        .expect("Save or Discard clears the draft");
    drop(phone);
    let phone = common::reopen(&path);
    assert_eq!(
        phone
            .device()
            .expect("the store")
            .get(&key)
            .expect("a read"),
        None,
        "a cleared draft does not come back after another kill"
    );
}

#[test]
fn a_locker_draft_is_never_kept_and_a_draft_names_its_vault() {
    let dir = tempfile::tempdir().expect("tempdir");
    let phone = common::phone(dir.path());
    let store = phone.device().expect("the device store opens");
    let vault = phone.device_vault_id();

    let locker = format!("draft.{vault}.locker_item");
    assert!(
        store
            .put_core_owned(&locker, &draft("locker_item", "secret", 1))
            .is_err()
    );
    assert!(store.delete_core_owned(&locker).is_err());
    assert_eq!(store.get(&locker).expect("a read"), None);

    let other = "draft.00000000-0000-0000-0000-000000000000.person";
    store
        .put_core_owned(other, &draft("person", "Elsewhere", 1))
        .expect("the registry takes any vault's draft key");
    assert!(
        store
            .list(&format!("draft.{vault}."))
            .expect("a list")
            .is_empty(),
        "another vault's draft is not this vault's"
    );
}
