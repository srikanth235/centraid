//! A structured form never throws edits away without asking, keeps a new form's draft, and a form
//! whose read failed can still be left.

use centraid_api_proto::core_v1 as wire;
use serde_json::json;

use super::promise_support::{command, last, open, phone, push, rendered, send, tap, text_change};

fn dismissed() -> wire::room_event::Kind {
    wire::room_event::Kind::Dismissed(wire::RoomDismissed {})
}

fn key(shown: &wire::RoomShown) -> &str {
    &shown.room.as_ref().expect("a room").key
}

const QUESTION: &str = "Discard changes?";

#[test]
fn an_edited_sheet_asks_and_keep_editing_returns_to_the_typed_words() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "guard-edit");
    let calendar = command(
        &handle,
        "container.create",
        json!({ "kind": "calendar", "title": "Work" }),
        "calendar",
    )["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    open(&handle, "calendar");
    let form = push(&handle, &format!("calendar/calendar/{calendar}/edit"));
    send(&handle, &form, text_change("field/title", 1, "Field work"));
    for leave in [tap("form/cancel"), dismissed()] {
        let asked = last(send(&handle, &form, leave));
        assert!(rendered(&asked).contains(QUESTION), "{}", rendered(&asked));
        assert_ne!(key(&asked), key(&form), "the question is its own sheet");
        assert_eq!(asked.transition, wire::RoomTransition::Push as i32);
        let kept = last(send(&handle, &asked, tap("confirm/no")));
        assert!(
            rendered(&kept).contains("Field work"),
            "{}",
            rendered(&kept)
        );
        assert!(!rendered(&kept).contains(QUESTION));
    }
    let asked = last(send(&handle, &form, tap("form/cancel")));
    let left = last(send(&handle, &asked, tap("confirm/yes")));
    assert_eq!(key(&left), "calendar", "{}", rendered(&left));
    let again = rendered(&push(
        &handle,
        &format!("calendar/calendar/{calendar}/edit"),
    ));
    assert!(!again.contains("Field work"), "{again}");
}

#[test]
fn an_untouched_form_closes_without_a_question() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "guard-untouched");
    open(&handle, "docs");
    let form = push(&handle, "docs/folders/new");
    let left = last(send(&handle, &form, tap("form/cancel")));
    assert_eq!(key(&left), "docs", "{}", rendered(&left));
}

#[test]
fn a_swiped_new_form_keeps_its_draft_and_the_restored_draft_can_be_saved() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "guard-draft");
    open(&handle, "docs");
    let form = push(&handle, "docs/folders/new");
    send(&handle, &form, text_change("field/name", 1, "Field folder"));
    let left = last(send(&handle, &form, dismissed()));
    assert_eq!(key(&left), "docs", "{}", rendered(&left));

    let restored = push(&handle, "docs/folders/new");
    let drawn = rendered(&restored);
    assert!(drawn.contains("Field folder"), "{drawn}");
    assert!(!drawn.contains("save_disabled"), "{drawn}");

    let asked = last(send(&handle, &restored, tap("form/cancel")));
    assert!(rendered(&asked).contains(QUESTION), "{}", rendered(&asked));
    send(&handle, &asked, tap("confirm/yes"));
    let fresh = rendered(&push(&handle, "docs/folders/new"));
    assert!(!fresh.contains("Field folder"), "{fresh}");
}

#[test]
fn a_form_whose_read_failed_has_a_way_out() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "guard-failed");
    open(&handle, "money");
    let failed = push(&handle, "money/txn/gone/edit");
    let drawn = rendered(&failed);
    assert!(drawn.contains("failed "), "{drawn}");
    assert!(drawn.contains("back \"Cancel\" #system/back"), "{drawn}");
    let left = last(send(&handle, &failed, tap("system/back")));
    assert_eq!(key(&left), "money", "{}", rendered(&left));
}

#[test]
fn saving_a_new_folder_from_add_closes_the_add_sheet_too() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "guard-add-folder");
    open(&handle, "docs");
    let add = push(&handle, "docs/add");
    let form = last(send(&handle, &add, tap("add/folder")));
    assert_eq!(key(&form), "docs/folders/new");
    send(&handle, &form, text_change("field/name", 1, "Papers"));
    let after = last(send(&handle, &form, tap("form/save")));
    assert_eq!(key(&after), "docs", "{}", rendered(&after));
}
