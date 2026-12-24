use centraid_domain::apps::calendar as calendar_reads;
use centraid_domain::read::Args;

use super::room_support::{change_text_seq, open, phone, reader, tap, text};

fn events(handle: &centraid_core::Handle) -> Vec<String> {
    reader(handle)
        .run(
            &calendar_reads::RANGE_SHORT,
            &Args::new()
                .text("low", "2026-01-01T00:00:00Z")
                .text("high", "2027-12-31T00:00:00Z"),
        )
        .expect("events")
        .rows
        .into_iter()
        .map(|event| format!("{} {}", event.title, event.starts))
        .collect()
}

#[test]
fn a_read_date_adds_and_an_unread_one_waits_for_a_chosen_date() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "calendar-quick");
    let quick = open(&handle, "calendar/quick/2026-11-27", false);
    assert!(text(&quick).contains("#quick/more"), "{}", text(&quick));

    let typed = change_text_seq(
        &handle,
        quick.instance,
        "field/quick",
        1,
        "Lunch with Ana next Friday 13:00",
    );
    let page = text(&typed.shown[0]);
    assert!(page.contains("was not read as a date"), "{page}");
    assert!(page.contains("Choose date"), "{page}");
    tap(&handle, quick.instance, "quick/add");
    assert!(events(&handle).is_empty(), "no date, nothing saved");

    let typed = change_text_seq(
        &handle,
        quick.instance,
        "field/quick",
        2,
        "Lunch with Ana tomorrow 13:00",
    );
    let page = text(&typed.shown[0]);
    assert!(
        page.contains("from “") && !page.contains("Choose date"),
        "{page}"
    );
    tap(&handle, quick.instance, "quick/add");
    let saved = events(&handle);
    assert_eq!(saved.len(), 1, "{saved:?}");
    assert!(saved[0].starts_with("Lunch with Ana "), "{saved:?}");
}

#[test]
fn more_options_carries_what_was_read_into_the_full_editor() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "calendar-quick-more");
    let quick = open(&handle, "calendar/quick/2026-11-27", false);
    change_text_seq(
        &handle,
        quick.instance,
        "field/quick",
        1,
        "Call the bank 2026-12-31 23:30",
    );
    let more = tap(&handle, quick.instance, "quick/more");
    let page = text(more.shown.last().expect("the editor"));
    for drawn in [
        "Call the bank",
        "2026-12-31T23:30",
        "2027-01-01T00:30",
        "More details",
    ] {
        assert!(page.contains(drawn), "{drawn}:\n{page}");
    }
    assert!(!page.contains("Second alert"), "{page}");
}

#[test]
fn a_title_typed_into_quick_add_outlives_a_kill_and_goes_once_saved_or_discarded() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "calendar-quick-draft");
    let quick = open(&handle, "calendar/quick/2026-11-27", false);
    change_text_seq(
        &handle,
        quick.instance,
        "field/quick",
        1,
        "Lunch with Ana tomorrow 13:00",
    );

    let again = open(&handle, "calendar/quick/2026-11-27", false);
    assert!(
        text(&again).contains("text #field/quick \"Lunch with Ana tomorrow 13:00\""),
        "{}",
        text(&again)
    );

    tap(&handle, again.instance, "quick/add");
    assert_eq!(events(&handle).len(), 1);
    let fresh = open(&handle, "calendar/quick/2026-11-27", false);
    assert!(
        !text(&fresh).contains("text #field/quick \"Lunch"),
        "{}",
        text(&fresh)
    );

    change_text_seq(&handle, fresh.instance, "field/quick", 1, "Call");
    change_text_seq(&handle, fresh.instance, "field/quick", 2, "");
    let emptied = open(&handle, "calendar/quick/2026-11-27", false);
    assert!(!text(&emptied).contains("Call"), "{}", text(&emptied));

    change_text_seq(&handle, emptied.instance, "field/quick", 1, "Dentist");
    let asked = tap(&handle, emptied.instance, "back");
    let asked = text(asked.shown.last().expect("the question"));
    assert!(asked.contains("Discard"), "{asked}");
    let kept = tap(&handle, emptied.instance, "confirm/no");
    assert!(text(kept.shown.last().expect("the sheet")).contains("Dentist"));
    tap(&handle, emptied.instance, "back");
    tap(&handle, emptied.instance, "confirm/yes");
    let gone = open(&handle, "calendar/quick/2026-11-27", false);
    assert!(!text(&gone).contains("Dentist"), "{}", text(&gone));
}

#[test]
fn more_options_keeps_the_words_through_a_kill_and_untyped_opens_the_half_written_event() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "calendar-quick-kill");
    let quick = open(&handle, "calendar/quick/2026-11-27", false);
    change_text_seq(
        &handle,
        quick.instance,
        "field/quick",
        1,
        "Call the bank 2026-12-31 23:30",
    );
    tap(&handle, quick.instance, "quick/more");

    let again = open(&handle, "calendar/new", false);
    for kept in ["Call the bank", "2026-12-31T23:30", "2027-01-01T00:30"] {
        assert!(text(&again).contains(kept), "{kept}:\n{}", text(&again));
    }

    let quick = open(&handle, "calendar/quick/2026-11-27", false);
    let more = tap(&handle, quick.instance, "quick/more");
    let page = text(more.shown.last().expect("the editor"));
    assert!(page.contains("Call the bank"), "{page}");
    assert!(page.contains("2026-12-31T23:30"), "{page}");

    let quick = open(&handle, "calendar/quick/2026-11-27", false);
    change_text_seq(&handle, quick.instance, "field/quick", 1, "Dentist");
    let more = tap(&handle, quick.instance, "quick/more");
    let page = text(more.shown.last().expect("the editor"));
    assert!(page.contains("Dentist"), "{page}");
    assert!(!page.contains("2026-12-31"), "{page}");
}

#[test]
fn a_day_with_words_after_it_says_that_it_was_not_read() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "calendar-quick-middle");
    let quick = open(&handle, "calendar/quick/2026-11-27", false);
    let typed = change_text_seq(
        &handle,
        quick.instance,
        "field/quick",
        1,
        "Tea with Zoe tomorrow 4pm at Third Wave",
    );
    let page = text(&typed.shown[0]);
    assert!(
        page.contains("“tomorrow 4pm at Third Wave” was not read as a date"),
        "{page}"
    );
}
