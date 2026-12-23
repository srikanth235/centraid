//! A structured form never throws edits away without asking, keeps a new form's draft, and a form
//! whose read failed can still be left.

use centraid_api_proto::core_v1 as wire;
use serde_json::json;

use super::promise_support::{
    bare_phone, command, last, open, phone, push, rendered, send, tap, text_change,
};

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
fn a_sheet_with_a_list_has_a_close_key_and_a_short_choice_has_none() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "guard-close");
    let note = command(
        &handle,
        "note.create",
        json!({ "title": "Lisbon", "body": "Tram 28" }),
        "note",
    )["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    open(&handle, "notes");
    for list in [
        format!("notes/note/{note}/attachments"),
        "settings/details".to_owned(),
        "docs/followed".to_owned(),
        "money/account/new/currency/USD".to_owned(),
    ] {
        let sheet = push(&handle, &list);
        let drawn = rendered(&sheet);
        let close = sheet
            .room
            .as_ref()
            .and_then(|room| room.header.as_ref()?.back.clone())
            .unwrap_or_else(|| panic!("no way out: {drawn}"));
        assert_eq!(close.label, "Dismiss", "{drawn}");
        let left = last(send(&handle, &sheet, tap(&close.selector_id)));
        assert_eq!(key(&left), "notes", "{}", rendered(&left));
    }
    for choice in ["docs/add", "home/add/health", "notes/trash/empty"] {
        let sheet = push(&handle, choice);
        let drawn = rendered(&sheet);
        assert!(!drawn.contains("back \""), "{drawn}");
        send(&handle, &sheet, dismissed());
    }
    let form = rendered(&push(&handle, "docs/folders/new"));
    assert!(!form.contains("system/back"), "{form}");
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

/// The app closed and opened again over the same files.
fn closed_and_opened(
    handle: centraid_core::Handle,
    dir: &std::path::Path,
) -> centraid_core::Handle {
    handle.close();
    let handle = bare_phone(dir, "guard-again");
    centraid_screens::attach(&handle);
    handle
}

#[test]
fn a_new_reminder_and_a_journal_entry_outlive_back_and_closing_the_app() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "guard-new");

    let inbox = open(&handle, "reminders/inbox");
    let row = last(send(&handle, &inbox, tap("key/add")));
    send(&handle, &row, text_change("field/quick", 1, "Buy stamps"));

    let entry = "notes/new/journal/2026-11-04";
    open(&handle, "notes/journal");
    let form = push(&handle, entry);
    send(&handle, &form, text_change("field/entry", 1, "A long walk"));
    let left = last(send(&handle, &form, tap("back")));
    assert_eq!(key(&left), "notes/journal", "{}", rendered(&left));

    let handle = closed_and_opened(handle, dir.path());
    let inbox = open(&handle, "reminders/inbox");
    let row = last(send(&handle, &inbox, tap("key/add")));
    assert!(rendered(&row).contains("Buy stamps"), "{}", rendered(&row));
    send(&handle, &row, tap("capture/return"));
    let inbox = open(&handle, "reminders/inbox");
    let row = last(send(&handle, &inbox, tap("key/add")));
    assert_eq!(
        rendered(&row).matches("Buy stamps").count(),
        1,
        "added, and no longer waiting: {}",
        rendered(&row)
    );

    open(&handle, "notes/journal");
    let form = push(&handle, "notes/new/journal/2026-11-05");
    let drawn = rendered(&form);
    assert!(drawn.contains("A long walk"), "{drawn}");
    assert!(drawn.contains("4 November"), "it names its day: {drawn}");
    let form = last(send(&handle, &form, text_change("field/mood", 2, "calm")));
    send(&handle, &form, tap("form/save"));
    let form = rendered(&push(&handle, "notes/new/journal/2026-11-05"));
    assert!(!form.contains("A long walk"), "{form}");
}

#[test]
fn every_small_edit_form_asks_once_before_it_throws_words_away() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "guard-small");
    let id = |name: &str, input: serde_json::Value| {
        command(&handle, name, input, name)["id"]
            .as_str()
            .expect("an id")
            .to_owned()
    };
    let task = id("task.add", json!({ "title": "Errand" }));
    let list = id(
        "container.create",
        json!({ "kind": "task_list", "title": "Home" }),
    );
    let category = id("category.add", json!({ "title": "Books" }));
    let rule = id(
        "rule.add",
        json!({ "match": "contains", "text": "BOOK", "category_id": category }),
    );
    let thread = command(
        &handle,
        "thread.save_turn",
        json!({"turn":{"question":{"text":"Hello"},"answer":{"outcome":"answered","text":"Hi"}}}),
        "chat",
    )["thread_id"]
        .as_str()
        .expect("a chat")
        .to_owned();
    for (page, field) in [
        (format!("reminders/task/{task}/edit"), "field/title"),
        (format!("reminders/list/{list}/sections/new"), "field/title"),
        (
            format!("money/category/{category}/edit"),
            "field/category-name",
        ),
        (format!("money/rule/{rule}/edit"), "field/rule-text"),
        ("health/day/2026-01-05/edit".to_owned(), "field/steps"),
        (format!("chat/{thread}/rename"), "field/title"),
    ] {
        open(&handle, "home");
        let form = push(&handle, &page);
        assert!(
            rendered(&form).contains(&format!("#{field}")),
            "{page}: {}",
            rendered(&form)
        );
        send(&handle, &form, text_change(field, 1, "4321"));
        for leave in [tap("form/cancel"), dismissed()] {
            let asked = last(send(&handle, &form, leave));
            assert!(
                rendered(&asked).contains(QUESTION),
                "{page}: {}",
                rendered(&asked)
            );
            send(&handle, &asked, tap("confirm/no"));
        }
    }
}
