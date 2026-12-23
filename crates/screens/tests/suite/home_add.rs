//! Home's plus: one box that makes a note, eight fixed choices that open the apps' own forms, and
//! every save back on Home with its sentence and Undo.

use centraid_api_proto::core_v1 as wire;
use serde_json::json;

use super::promise_support::{self, stage_bytes};
use super::room_support::{
    change_text, change_text_seq, command, first, key_of, open, passed, phone, room_call,
    status_of, tap, text, unlock_wall,
};

const WORDS: &str = "Dentist tomorrow 15:00 ₹200";

fn sheet(handle: &centraid_core::Handle) -> wire::RoomShown {
    let mut home = room_call(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: "home".to_owned(),
            tab: "home".to_owned(),
            root: true,
            time_zone: "Asia/Kolkata".to_owned(),
            ..Default::default()
        }),
    )
    .shown
    .remove(0);
    if text(&home).contains("welcome/start") {
        let connect = first(tap(handle, home.instance, "welcome/start"));
        home = first(tap(handle, connect.instance, "connect/continue"));
    }
    first(tap(handle, home.instance, "home/add"))
}

fn sheet_with(handle: &centraid_core::Handle, words: &str) -> wire::RoomShown {
    let sheet = sheet(handle);
    first(change_text(handle, sheet.instance, "field/words", words))
}

fn said(shown: &wire::RoomShown) -> (&str, bool) {
    let line = status_of(shown).unwrap_or_else(|| panic!("no message: {}", text(shown)));
    (&line.sentence, line.action_label == "Undo")
}

fn dismissed(handle: &centraid_core::Handle, instance: u64) -> wire::RoomResponse {
    room_call(
        handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance,
            event: Some(wire::RoomEvent {
                kind: Some(wire::room_event::Kind::Dismissed(wire::RoomDismissed {})),
            }),
        }),
    )
}

#[test]
fn the_sheet_is_one_note_box_and_eight_choices_that_never_change() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "home-add-sheet");
    let empty = sheet(&handle);
    assert_eq!(key_of(&empty), "home/add");
    let before = text(&empty);
    assert!(before.contains("\"Write a note\""), "{before}");
    assert!(before.contains("focused"), "{before}");
    let choices = |drawn: &str| {
        drawn
            .lines()
            .filter(|line| line.trim_start().starts_with("tile"))
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    assert_eq!(choices(&before).len(), 8, "{before}");
    for word in [
        "Reminder",
        "Event",
        "Transaction",
        "Person",
        "Photo",
        "Document",
        "Health entry",
        "Locker item",
    ] {
        assert!(before.contains(&format!("\"{word}\"")), "{word}: {before}");
    }
    assert!(!save_enabled(&empty));
    let typed = first(change_text(&handle, empty.instance, "field/words", WORDS));
    assert!(save_enabled(&typed));
    assert_eq!(choices(&text(&typed)), choices(&before));
    let spaces = first(change_text_again(&handle, &typed, 2, "   "));
    assert!(!save_enabled(&spaces));
}

fn change_text_again(
    handle: &centraid_core::Handle,
    shown: &wire::RoomShown,
    seq: u64,
    words: &str,
) -> wire::RoomResponse {
    change_text_seq(handle, shown.instance, "field/words", seq, words)
}

fn save_enabled(shown: &wire::RoomShown) -> bool {
    let room = shown.room.as_ref().expect("room");
    let Some(wire::room::State::Ready(ready)) = &room.state else {
        panic!("not ready: {}", text(shown))
    };
    ready
        .blocks
        .iter()
        .find_map(|block| match &block.kind {
            Some(wire::room_block::Kind::Form(form)) => match &form.save {
                Some(wire::room_form::Save::Explicit(save)) => Some(save.save_enabled),
                _ => None,
            },
            _ => None,
        })
        .expect("a save key")
}

#[test]
fn save_note_makes_a_note_of_the_words_and_undo_takes_it_back() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "home-add-note");
    let typed = sheet_with(&handle, WORDS);
    let home = first(tap(&handle, typed.instance, "form/save"));
    assert_eq!(key_of(&home), "home");
    assert_eq!(said(&home), ("Note added", true));
    let notes = open(&handle, "notes", true);
    assert!(text(&notes).contains(WORDS), "{}", text(&notes));
    for app in ["reminders/inbox", "calendar", "money"] {
        let page = text(&open(&handle, app, true));
        assert!(!page.contains("Dentist"), "{app}: {page}");
    }

    let typed = sheet_with(&handle, "Second thought");
    let home = first(tap(&handle, typed.instance, "form/save"));
    let undo = status_of(&home).expect("undo").action_selector_id.clone();
    tap(&handle, home.instance, &undo);
    let notes = text(&open(&handle, "notes", true));
    assert!(!notes.contains("Second thought"), "{notes}");
    assert!(!text(&sheet(&handle)).contains("Second thought"));
}

#[test]
fn the_words_go_into_the_chosen_form_exactly_as_typed_and_every_save_returns_to_home() {
    for (choice, form_key, field, sentence) in [
        (
            "add/reminder",
            "reminders/new",
            "field/title",
            "Reminder added",
        ),
        ("add/event", "calendar/new", "field/title", "Event added"),
        ("add/person", "people/new", "field/name", "Person added"),
    ] {
        let dir = tempfile::tempdir().expect("tempdir");
        let handle = phone(dir.path(), "home-add-form");
        let typed = sheet_with(&handle, WORDS);
        let form = first(tap(&handle, typed.instance, choice));
        assert_eq!(key_of(&form), form_key);
        let drawn = text(&form);
        let line = drawn
            .lines()
            .find(|line| line.contains(field))
            .unwrap_or_else(|| panic!("{field}: {drawn}"));
        assert!(line.contains(WORDS), "{line}");
        let home = first(tap(&handle, form.instance, "form/save"));
        assert_eq!(key_of(&home), "home", "{}", text(&home));
        assert_eq!(said(&home), (sentence, true));
        assert_eq!(home.transition, wire::RoomTransition::Pop as i32);
    }
}

#[test]
fn the_new_reminder_form_reads_no_date_from_the_words() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "home-add-reminder");
    let typed = sheet_with(&handle, "Call Ana tomorrow");
    let form = first(tap(&handle, typed.instance, "add/reminder"));
    assert!(text(&form).contains("\"New reminder\""), "{}", text(&form));
    let edited = first(change_text_seq(
        &handle,
        form.instance,
        "field/title",
        1,
        "Call Ana and Ben tomorrow",
    ));
    let drawn = text(&edited);
    assert!(drawn.contains("Call Ana and Ben tomorrow"), "{drawn}");
    let home = first(tap(&handle, edited.instance, "form/save"));
    assert_eq!(said(&home), ("Reminder added", true));
    let inbox = text(&open(&handle, "reminders/inbox", true));
    assert!(inbox.contains("Call Ana and Ben tomorrow"), "{inbox}");
}

#[test]
fn a_transaction_takes_the_words_as_its_payee() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "home-add-money");
    command(
        &handle,
        "account.add",
        json!({ "title": "Current", "currency": "INR", "type": "cash" }),
        "account",
    );
    let typed = sheet_with(&handle, "Corner shop");
    let form = first(tap(&handle, typed.instance, "add/transaction"));
    assert_eq!(key_of(&form), "money/new");
    let drawn = text(&form);
    assert!(
        drawn
            .lines()
            .any(|line| line.contains("field/title") && line.contains("Corner shop")),
        "{drawn}"
    );
}

#[test]
fn photo_document_health_and_locker_leave_the_words_in_the_box() {
    for (choice, opens) in [
        ("add/document", "docs/add"),
        ("add/health", "home/add/health"),
        ("add/locker", "locker"),
    ] {
        let dir = tempfile::tempdir().expect("tempdir");
        let handle = phone(dir.path(), "home-add-keeps");
        let typed = sheet_with(&handle, "Not for this one");
        let page = first(tap(&handle, typed.instance, choice));
        assert_eq!(key_of(&page), opens);
        assert!(!text(&page).contains("Not for this one"), "{}", text(&page));
        assert!(
            text(&sheet(&handle)).contains("Not for this one"),
            "{choice}"
        );
    }
}

#[test]
fn a_photo_is_picked_from_the_sheet_and_lands_on_home() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = promise_support::phone(dir.path(), "home-add-photo");
    let typed = sheet_with(&handle, "Kept words");
    let asked = tap(&handle, typed.instance, "add/photo");
    let effect = asked
        .effects
        .iter()
        .find(|effect| matches!(effect.kind, Some(wire::shell_effect::Kind::PickPhoto(_))))
        .unwrap_or_else(|| panic!("no picker: {asked:?}"))
        .effect_id;
    let png = b"\x89PNG\r\n\x1a\n";
    let home = first(room_call(
        &handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance: typed.instance,
            event: Some(wire::RoomEvent {
                kind: Some(wire::room_event::Kind::EffectResult(
                    wire::ShellEffectResult {
                        effect_id: effect,
                        outcome: Some(wire::shell_effect_result::Outcome::Picked(
                            wire::ShellPicked {
                                items: vec![wire::ShellPickedItem {
                                    name: "hill.png".to_owned(),
                                    media_type: "image/png".to_owned(),
                                    size: png.len() as u64,
                                    stage_handle: Some(stage_bytes(&handle, "image/png", png)),
                                    ..Default::default()
                                }],
                            },
                        )),
                    },
                )),
            }),
        }),
    ));
    assert_eq!(key_of(&home), "home");
    assert_eq!(said(&home), ("Photo added", true));
    assert!(text(&sheet(&handle)).contains("Kept words"));
}

#[test]
fn a_health_entry_is_a_reading_or_a_workout() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "home-add-health");
    let choice = first(tap(&handle, sheet(&handle).instance, "add/health"));
    let form = first(tap(&handle, choice.instance, "health/reading"));
    assert_eq!(key_of(&form), "health/reading/new");
    change_text(&handle, form.instance, "field/value", "71");
    let home = first(tap(&handle, form.instance, "form/save"));
    assert_eq!(key_of(&home), "home", "{}", text(&home));
    assert_eq!(said(&home), ("Health entry added", true));
}

#[test]
fn a_locked_locker_asks_first_and_then_opens_the_new_item() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "home-add-locker");
    let wall = first(tap(&handle, sheet(&handle).instance, "add/locker"));
    assert_eq!(key_of(&wall), "locker");
    let form = unlock_wall(&handle, &wall, passed());
    assert_eq!(key_of(&form), "locker/new", "{}", text(&form));
    change_text(&handle, form.instance, "field/title", "Wifi at home");
    let home = first(tap(&handle, form.instance, "form/save"));
    assert_eq!(key_of(&home), "home", "{}", text(&home));
    assert_eq!(said(&home), ("Locker item added", true));
}

fn relaunch(dir: &std::path::Path, ids: &str) -> centraid_core::Handle {
    let handle = promise_support::bare_phone(dir, ids);
    centraid_screens::attach(&handle);
    handle
}

fn launched(handle: &centraid_core::Handle) -> Vec<wire::RoomShown> {
    room_call(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: "home".to_owned(),
            tab: "home".to_owned(),
            root: true,
            ..Default::default()
        }),
    )
    .shown
}

#[test]
fn closing_keeps_the_words_without_opening_the_sheet_by_itself_later() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "home-add-draft");
    for leave in ["form/cancel", ""] {
        let typed = sheet_with(&handle, "Half a thought");
        let home = first(if leave.is_empty() {
            dismissed(&handle, typed.instance)
        } else {
            tap(&handle, typed.instance, leave)
        });
        assert_eq!(key_of(&home), "home", "{}", text(&home));
        assert!(status_of(&home).is_none());
        assert!(text(&sheet(&handle)).contains("Half a thought"));
        first(tap(&handle, sheet(&handle).instance, "form/cancel"));
    }
    drop(handle);
    let handle = relaunch(dir.path(), "home-add-draft-2");
    assert_eq!(launched(&handle).len(), 1);

    sheet_with(&handle, "Cut off");
    drop(handle);
    let handle = relaunch(dir.path(), "home-add-draft-3");
    let shown = launched(&handle);
    let top = shown.last().expect("a room");
    assert_eq!(key_of(top), "home/add");
    assert!(text(top).contains("Cut off"), "{}", text(top));
}

#[test]
fn leaving_a_form_opened_from_the_plus_returns_to_home() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "home-add-leave");
    let form = first(tap(&handle, sheet(&handle).instance, "add/event"));
    let home = first(dismissed(&handle, form.instance));
    assert_eq!(key_of(&home), "home", "{}", text(&home));
}
