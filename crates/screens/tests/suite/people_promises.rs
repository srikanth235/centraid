//! What People owes a member who edits: a new-person draft survives reopening and is cleared by
//! Save and by Discard; removing a contact point and a date is one undoable save; a stale save is
//! refused and keeps what was typed; clearing an optional field really clears it; a merge asks
//! first; Trash restores and deletes forever with an observable result.

use centraid_core::Handle;
use centraid_domain::apps::people as people_reads;
use centraid_domain::read::Args;
use centraid_screens::room::snapshot;
use serde_json::json;

use super::promise_support::{command, last, open, phone, read, rendered, send, tap, text_change};

const PRIYA: &str = "01900000-0000-7000-8000-000000000010";
const ROHAN: &str = "01900000-0000-7000-8000-000000000020";
const DUPLICATE: &str = "01900000-0000-7000-8000-000000000030";

fn world(dir: &std::path::Path) -> Handle {
    let handle = phone(dir, "people-promises");
    command(
        &handle,
        "person.add",
        json!({
            "id": PRIYA, "title": "Priya Nair", "role": "Architect", "org": "Studio North",
            "nickname": "Pri", "met": "Design week", "cadence_days": 14
        }),
        "seed-priya",
    );
    command(
        &handle,
        "person.save_contact_point",
        json!({ "id": PRIYA, "kind": "phone", "value": "+1 555 010 2020", "label": "Mobile", "preferred": true }),
        "seed-cp-1",
    );
    command(
        &handle,
        "person.save_contact_point",
        json!({ "id": PRIYA, "kind": "email", "value": "priya@studionorth.example", "label": "Work" }),
        "seed-cp-2",
    );
    command(
        &handle,
        "person.add_date",
        json!({ "id": PRIYA, "kind": "birthday", "date": "1990-05-14" }),
        "seed-date-1",
    );
    command(
        &handle,
        "person.add",
        json!({ "id": ROHAN, "title": "Rohan Patel", "role": "Designer", "org": "Studio North" }),
        "seed-rohan",
    );
    handle
}

fn edit_key(id: &str) -> String {
    format!("person/{id}/edit")
}

#[test]
fn a_new_person_draft_survives_reopening_and_is_cleared_by_discard_and_by_save() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = world(dir.path());

    let form = open(&handle, "people/new");
    snapshot::assert_room("people_new_form", form.room.as_ref().expect("the form"));
    send(&handle, &form, text_change("field/name", 1, "Samira Chen"));
    send(&handle, &form, text_change("field/role", 1, "Editor"));

    let reopened = open(&handle, "people/new");
    let text = rendered(&reopened);
    assert!(text.contains("Samira Chen"), "{text}");
    assert!(text.contains("drafted"), "{text}");

    let sheet = last(send(&handle, &reopened, tap("form/cancel")));
    assert!(rendered(&sheet).contains("Discard changes?"));
    send(&handle, &sheet, tap("confirm/yes"));
    let clean = open(&handle, "people/new");
    assert!(
        !rendered(&clean).contains("Samira Chen"),
        "Discard clears the draft"
    );

    send(&handle, &clean, text_change("field/name", 1, "Samira Chen"));
    send(&handle, &clean, tap("form/save"));
    let after_save = rendered(&open(&handle, "people/new"));
    assert!(
        !after_save.contains("Samira Chen") && !after_save.contains("drafted"),
        "a saved person is not restored as a draft: {after_save}"
    );
    assert!(rendered(&open(&handle, "people")).contains("Samira Chen"));

    let edit = open(&handle, &edit_key(PRIYA));
    snapshot::assert_room(
        "people_edit_form",
        edit.room.as_ref().expect("the edit form"),
    );
}

#[test]
fn removing_a_contact_point_and_a_date_is_one_save_and_one_undo() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = world(dir.path());

    let edit = open(&handle, &edit_key(PRIYA));
    send(&handle, &edit, tap("repeat/cp/1/remove"));
    send(&handle, &edit, tap("repeat/dt/3/remove"));
    let discard = last(send(&handle, &edit, tap("form/cancel")));
    assert!(rendered(&discard).contains("Discard changes?"));
    send(&handle, &discard, tap("confirm/yes"));

    let unchanged = open(&handle, &edit_key(PRIYA));
    let text = rendered(&unchanged);
    assert!(
        text.contains("priya@studionorth.example"),
        "a discarded removal changes nothing"
    );
    assert!(
        text.contains("Mon 14 May"),
        "a discarded removal changes nothing"
    );

    send(&handle, &unchanged, tap("repeat/cp/1/remove"));
    send(&handle, &unchanged, tap("repeat/dt/3/remove"));
    let saved = last(send(&handle, &unchanged, tap("form/save")));
    let status = saved
        .room
        .as_ref()
        .and_then(|room| room.status_line.as_ref())
        .expect("one save status");
    assert_eq!(
        status.action_label, "Undo",
        "the removals are one undoable commit"
    );

    let restored = last(send(&handle, &saved, tap("status/undo")));
    assert!(
        restored
            .room
            .as_ref()
            .is_some_and(|room| room.status_line.is_some())
    );
    let text = rendered(&open(&handle, &edit_key(PRIYA)));
    assert!(text.contains("priya@studionorth.example"), "{text}");
    assert!(text.contains("Mon 14 May"), "{text}");
}

#[test]
fn a_stale_person_save_is_refused_keeps_the_typed_words_and_loses_nothing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = world(dir.path());

    let edit = open(&handle, &edit_key(PRIYA));
    send(
        &handle,
        &edit,
        text_change("field/name", 1, "Stale local name"),
    );
    command(
        &handle,
        "person.edit",
        json!({ "id": PRIYA, "title": "Priya Newer" }),
        "concurrent-person-edit",
    );
    let refused = last(send(&handle, &edit, tap("form/save")));
    let room = refused.room.as_ref().expect("the form");
    let status = room.status_line.as_ref().expect("a refusal");
    assert!(status.refused, "{room:#?}");
    assert!(rendered(&refused).contains("Stale local name"));

    let latest = rendered(&open(&handle, &edit_key(PRIYA)));
    assert!(latest.contains("Priya Newer"), "{latest}");
    assert!(latest.contains("priya@studionorth.example"), "{latest}");
    assert!(latest.contains("Mon 14 May"), "{latest}");
}

#[test]
fn clearing_an_optional_profile_field_clears_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = world(dir.path());
    let edit = open(&handle, &edit_key(PRIYA));
    for selector in ["field/role", "field/org", "field/nickname", "field/met"] {
        send(&handle, &edit, text_change(selector, 1, ""));
    }
    send(
        &handle,
        &edit,
        centraid_api_proto::core_v1::room_event::Kind::Change(
            centraid_api_proto::core_v1::RoomChange {
                selector_id: "field/cadence_every".to_owned(),
                seq: 1,
                value: Some(centraid_api_proto::core_v1::room_change::Value::Option(
                    "never".to_owned(),
                )),
            },
        ),
    );
    send(&handle, &edit, tap("form/save"));
    let detail = read(
        &handle,
        &people_reads::BY_ID,
        &Args::new().text("id", PRIYA),
    )
    .remove(0);
    assert_eq!(detail.role, None);
    assert_eq!(detail.org, None);
    assert_eq!(detail.nickname, None);
    assert_eq!(detail.met, None);
    assert_eq!(detail.cadence_days, None);
}

#[test]
fn a_merge_asks_first_and_then_keeps_the_one_the_member_chose() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = world(dir.path());
    command(
        &handle,
        "person.add",
        json!({ "id": DUPLICATE, "title": "Priya N." }),
        "seed-dup",
    );

    let pick = open(&handle, &format!("person/{DUPLICATE}/merge"));
    let confirm = last(send(&handle, &pick, tap(&format!("merge/{PRIYA}"))));
    snapshot::assert_room(
        "people_merge_confirm",
        confirm.room.as_ref().expect("the confirm"),
    );

    let merged = last(send(&handle, &confirm, tap("confirm/yes")));
    assert_eq!(
        merged.room.as_ref().map(|room| room.key.clone()),
        Some(format!("person/{PRIYA}"))
    );
    let list = rendered(&open(&handle, "people"));
    assert!(list.contains("Priya Nair"));
    assert!(!list.contains("Priya N."));
}

#[test]
fn a_trashed_person_can_be_restored_or_deleted_forever_after_asking() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = world(dir.path());
    command(
        &handle,
        "entity.trash",
        json!({ "ids": [ROHAN] }),
        "trash-rohan",
    );

    let trash = open(&handle, "people/trash");
    snapshot::assert_room("people_trash", trash.room.as_ref().expect("the trash"));
    let restored = last(send(
        &handle,
        &trash,
        tap(&format!("trash/{ROHAN}/restore")),
    ));
    let mut room = restored.room.clone().expect("the trash after restoring");
    room.status_line = None;
    assert!(!snapshot::render(&room).contains("Rohan Patel"));
    assert!(rendered(&open(&handle, "people")).contains("Rohan Patel"));

    command(
        &handle,
        "entity.trash",
        json!({ "ids": [ROHAN] }),
        "trash-rohan-again",
    );
    let trash = open(&handle, "people/trash");
    let confirm = last(send(&handle, &trash, tap(&format!("trash/{ROHAN}/purge"))));
    assert!(rendered(&confirm).contains("Delete this person forever?"));
    let after = last(send(&handle, &confirm, tap("confirm/yes")));
    assert!(rendered(&after).contains("Trash is empty."));
}
