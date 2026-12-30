//! The Generate sheet over an item's form (#1301).

use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use centraid_core::rooms::RoomCtx as _;
use wire::room_block::Kind;
use wire::room_field::Input;

use super::locker_form::{field, labels, secret, unlocked};
use super::room_support::*;

fn sheet(handle: &Handle) -> (wire::RoomShown, wire::RoomShown) {
    let form = open(handle, "locker/new", true);
    let sheet = first(tap(handle, form.instance, "gen/make"));
    assert_eq!(key_of(&sheet), "locker/generate");
    let room = sheet.room.as_ref().expect("a room");
    assert_eq!(room.kind, wire::RoomKind::Sheet as i32);
    assert!(room.secure);
    (form, sheet)
}

/// What was made, without the places its line may end.
fn made(shown: &wire::RoomShown) -> String {
    drawn(shown).replace('\u{200B}', "")
}

fn drawn(shown: &wire::RoomShown) -> String {
    let Some(wire::room::State::Ready(ready)) = &shown.room.as_ref().expect("room").state else {
        panic!("not ready");
    };
    ready
        .blocks
        .iter()
        .find_map(|block| match &block.kind {
            Some(Kind::Made(made)) => Some(made.text.clone()),
            _ => None,
        })
        .expect("what was made")
}

fn can_be_used(shown: &wire::RoomShown) -> bool {
    let Some(wire::room::State::Ready(ready)) = &shown.room.as_ref().expect("room").state else {
        return false;
    };
    ready.blocks.iter().any(|block| {
        matches!(&block.kind, Some(Kind::Form(form))
            if matches!(&form.save, Some(wire::room_form::Save::Explicit(save)) if save.save_enabled))
    })
}

fn slider(shown: &wire::RoomShown, selector: &str) -> wire::RoomSlider {
    match &field(shown, selector).input {
        Some(Input::Slider(slider)) => *slider,
        other => panic!("not a slider: {other:?}"),
    }
}

#[test]
fn each_kind_is_drawn_to_its_own_settings() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = unlocked(dir.path(), "make-kinds");
    let (_, sheet) = sheet(&handle);
    assert_eq!(labels(&sheet), ["Length", "Symbols"]);
    assert_eq!(made(&sheet).chars().count(), 20);
    assert!(can_be_used(&sheet));

    let words = first(change_option(
        &handle,
        sheet.instance,
        "choice/kind",
        "words",
    ));
    assert_eq!(
        labels(&words),
        [
            "How many",
            "Between words",
            "Capital letters",
            "Add a number"
        ]
    );
    assert!(format!("{words:?}").contains("Electronic Frontier Foundation"));
    let count = slider(&words, "field/count");
    assert_eq!((count.value, count.least, count.most), (4, 3, 7));
    assert_eq!(made(&words).split('-').count(), 5);
    assert!(made(&words).ends_with(|last: char| last.is_ascii_digit()));
    assert_eq!(drawn(&words).split("-\u{200B}").count(), 5);
    let six = first(change_integer(&handle, sheet.instance, "field/count", 1, 6));
    assert_eq!(slider(&six, "field/count").value, 6);
    assert_eq!(made(&six).split('-').count(), 7);
    let number = first(change_flag(&handle, sheet.instance, "field/number", false));
    assert!(
        made(&number)
            .chars()
            .all(|each| each == '-' || each.is_ascii_lowercase())
    );
    let capitals = first(change_flag(&handle, sheet.instance, "field/capitals", true));
    assert!(
        made(&capitals)
            .split('-')
            .all(|word| word.starts_with(char::is_uppercase))
    );
    let spaced = first(change_option(&handle, sheet.instance, "field/between", " "));
    assert_eq!(made(&spaced).split(' ').count(), 6);

    let pin = first(change_option(&handle, sheet.instance, "choice/kind", "pin"));
    let digits = slider(&pin, "field/digits");
    assert_eq!((digits.value, digits.least, digits.most), (6, 4, 12));
    let read = made(&pin);
    assert_eq!(read.split(' ').count(), 6);
    assert!(
        read.split(' ')
            .all(|digit| digit.len() == 1 && digit.chars().all(|one| one.is_ascii_digit()))
    );
    let used = tap(&handle, sheet.instance, "form/save");
    let kept = secret(&shown_at(&used, "locker/new"), "field/password")
        .value
        .clone();
    assert_eq!(kept, read.replace(' ', ""));
}

#[test]
fn a_number_past_the_slider_changes_nothing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = unlocked(dir.path(), "make-limits");
    let (_, sheet) = sheet(&handle);
    let pin = first(change_option(&handle, sheet.instance, "choice/kind", "pin"));
    let before = made(&pin);
    for (seq, past) in [(1, 3), (2, 13), (3, -1), (4, i64::MAX)] {
        let answer = change_integer(&handle, sheet.instance, "field/digits", seq, past);
        for shown in &answer.shown {
            assert_eq!(slider(shown, "field/digits").value, 6);
            assert_eq!(made(shown), before);
        }
    }
}

#[test]
fn another_one_draws_again_and_use_puts_it_shown_in_the_form() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = unlocked(dir.path(), "make-use");
    let (form, sheet) = sheet(&handle);
    change_option(&handle, sheet.instance, "choice/kind", "words");
    let again = first(tap(&handle, sheet.instance, "again"));
    let value = made(&again);
    let answer = tap(&handle, sheet.instance, "form/save");
    let form = shown_at(&answer, key_of(&form));
    let password = secret(&form, "field/password");
    assert_eq!(password.value, value);
    assert!(password.shown);
}

#[test]
fn wrapping_keeps_the_words_intact_through_use_save_and_copy() {
    for separator in ["-", " ", ".", ",", "_"] {
        let dir = tempfile::tempdir().expect("tempdir");
        let handle = unlocked(dir.path(), "make-copy");
        let (form, sheet) = sheet(&handle);
        change_option(&handle, sheet.instance, "choice/kind", "words");
        change_option(&handle, sheet.instance, "field/between", separator);
        let words = first(change_integer(&handle, sheet.instance, "field/count", 1, 7));
        let value = made(&words);
        assert_eq!(value.split(separator).count(), 8);
        let used = tap(&handle, sheet.instance, "form/save");
        assert!(secret(&shown_at(&used, "locker/new"), "field/password").value == value);
        change_text(&handle, form.instance, "field/title", "Example");
        tap(&handle, form.instance, "form/save");
        let item = super::locker_form::only_item(&handle);
        let id = centraid_vault::commands::locker::field_id_of(&item, "password");
        let detail = open(&handle, &format!("locker/item/{item}"), false);
        let answer = tap(&handle, detail.instance, &format!("field/{id}/copy"));
        let Some(wire::shell_effect::Kind::ClipboardCopy(copy)) = &answer.effects[0].kind else {
            panic!("nothing was copied");
        };
        assert!(copy.sealed && copy.text == value);
    }
}

#[test]
fn leaving_the_sheet_leaves_the_form_as_it_was() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = unlocked(dir.path(), "make-cancel");
    let (form, sheet) = sheet(&handle);
    let value = made(&sheet);
    let answer = tap(&handle, sheet.instance, "form/cancel");
    let form = shown_at(&answer, key_of(&form));
    assert!(secret(&form, "field/password").value.is_empty());
    assert!(!text(&form).contains(&value));
}

#[test]
fn what_was_made_goes_when_locker_locks_and_is_never_scored() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = unlocked(dir.path(), "make-lock");
    let (_, sheet) = sheet(&handle);
    let value = made(&sheet);
    let said = text(&sheet).to_lowercase();
    for score in ["strong", "weak", "strength", "score", "excellent", "crack"] {
        assert!(!said.contains(score), "{said}");
    }
    handle.locker_lock().expect("locks");
    let after = format!("{:?} {:?}", background(&handle), foreground(&handle));
    assert!(!after.contains(&value));
    let later = open(&handle, "locker/generate", true);
    assert!(!text(&later).contains(&value));
}
