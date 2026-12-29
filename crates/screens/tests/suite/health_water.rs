use centraid_core::Handle;
use centraid_domain::apps::health::water as reads;
use centraid_domain::read::Args;
use centraid_vault::clock::{Ids as _, SeededIds};
use serde_json::json;

use super::room_support::{
    change_text_seq, command, first, key_of, open, phone, reader, shown_at, status_of, tap, text,
};

const TODAY: &str = "2026-11-26";
const WATER: &str = "health/water";

fn drinks(handle: &Handle) -> Vec<reads::Drink> {
    reader(handle)
        .run(&reads::DAY, &Args::new().day("day", TODAY))
        .expect("today's drinks")
        .rows
}

fn earlier(handle: &Handle, at: &str, ml: i64) {
    let id = SeededIds::new(at).next();
    command(
        handle,
        "reading.log",
        json!({ "id": id, "at": at, "offset_min": 0, "size": "other", "ml": ml }),
        at,
    );
}

#[test]
fn one_tap_adds_a_glass_and_one_undo_takes_it_back() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "water-tap");
    let page = open(&handle, WATER, false);
    let said = text(&page);
    assert!(said.contains("Nothing recorded today."), "{said}");
    assert!(!said.contains("so far"), "{said}");

    let glass = tap(&handle, page.instance, "drink/glass");
    let glass = first(glass);
    assert_eq!(status_of(&glass).expect("a line").sentence, "Added 250 ml");
    let glass = tap(&handle, page.instance, "drink/bottle");
    let said = text(&first(glass));
    assert!(said.contains("750 ml so far"), "{said}");
    assert_eq!(drinks(&handle).len(), 2);

    let undone = tap(&handle, page.instance, "status/undo");
    assert!(text(&first(undone)).contains("250 ml so far"));
    assert_eq!(drinks(&handle).len(), 1);
}

#[test]
fn the_sizes_the_member_set_are_the_ones_added() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "water-sizes");
    let page = open(&handle, WATER, false);
    let sheet = shown_at(
        &tap(&handle, page.instance, "key/sizes"),
        "health/water/sizes",
    );
    change_text_seq(&handle, sheet.instance, "field/glass", 1, "nothing");
    let refused = first(tap(&handle, sheet.instance, "form/save"));
    assert_eq!(key_of(&refused), "health/water/sizes");
    change_text_seq(&handle, sheet.instance, "field/glass", 2, "300");
    tap(&handle, sheet.instance, "form/save");
    let page = open(&handle, WATER, false);
    assert!(text(&page).contains("300 ml"), "{}", text(&page));
    tap(&handle, page.instance, "drink/glass");
    assert_eq!(drinks(&handle)[0].ml, 300);
}

#[test]
fn any_amount_is_asked_about_only_when_it_is_odd() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "water-other");
    let page = open(&handle, WATER, false);
    let sheet = shown_at(
        &tap(&handle, page.instance, "drink/other"),
        "health/water/other",
    );
    for (seq, typed, kept) in [(1, "0", None), (2, "9000", None), (3, "330", Some(330))] {
        change_text_seq(&handle, sheet.instance, "field/amount", seq, typed);
        let answer = tap(&handle, sheet.instance, "form/save");
        if typed == "9000" {
            let asked = first(answer);
            assert_ne!(key_of(&asked), "health/water/other");
            tap(&handle, asked.instance, "confirm/yes");
        }
        assert_eq!(drinks(&handle).first().map(|drink| drink.ml), kept);
    }
}

#[test]
fn the_week_shows_recorded_days_and_today_as_still_running() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "water-week");
    earlier(&handle, "2026-11-24T09:00:00Z", 1_750);
    earlier(&handle, "2026-11-26T07:00:00Z", 1_250);
    let page = text(&open(&handle, WATER, false));
    assert!(page.contains("1.25 L so far"), "{page}");
    assert!(page.contains("So far today · 1.25 L"), "{page}");
    assert!(page.contains("Tuesday · 1.75 L"), "{page}");
    assert_eq!(page.matches("running").count(), 1, "{page}");
    assert_eq!(page.matches("x_tick").count(), 7, "{page}");
}

#[test]
fn water_is_on_summary_once_it_holds_something_and_always_in_more() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "water-summary");
    let summary = text(&open(&handle, "health", true));
    assert!(!summary.contains("#kept/water"), "{summary}");
    assert!(summary.contains("#more/water"), "{summary}");
    earlier(&handle, "2026-11-26T07:00:00Z", 1_250);
    let summary = text(&open(&handle, "health", true));
    assert!(summary.contains("#kept/water"), "{summary}");
    assert!(summary.contains("1.25 L so far"), "{summary}");
}
