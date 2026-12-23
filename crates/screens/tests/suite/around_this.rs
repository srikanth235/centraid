//! "Around this" shows the three items closest in time, and "Show all" opens the rest.

use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use serde_json::json;

use super::promise_support::{command, last, open, phone, rendered, send, tap};

fn event(handle: &Handle, title: &str, starts: &str, ends: &str) -> String {
    command(
        handle,
        "event.propose",
        json!({ "title": title, "starts": starts, "ends": ends, "timing": "floating" }),
        &format!("event-{title}"),
    )["id"]
        .as_str()
        .expect("event id")
        .to_owned()
}

fn around(shown: &wire::RoomShown) -> Vec<String> {
    rendered(shown)
        .lines()
        .filter(|line| line.trim_start().starts_with("row #around/"))
        .map(|line| line.split('"').nth(1).unwrap_or_default().to_owned())
        .collect()
}

fn page(handle: &Handle, id: &str) -> wire::RoomShown {
    open(handle, &format!("calendar/event/{id}"))
}

#[test]
fn the_three_closest_in_time_show_in_the_sections_order_and_a_spanning_event_is_closest() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "around-closest");
    let here = event(&handle, "Here", "2026-11-26T10:00", "2026-11-26T10:30");
    for (title, starts, ends) in [
        ("Early", "2026-11-26T06:00", "2026-11-26T06:10"),
        ("Morning", "2026-11-26T08:00", "2026-11-26T08:10"),
        ("Soon", "2026-11-26T10:45", "2026-11-26T10:55"),
        ("Late", "2026-11-26T23:00", "2026-11-26T23:10"),
    ] {
        event(&handle, title, starts, ends);
    }
    event(&handle, "Overnight", "2026-11-25T22:00", "2026-11-26T11:00");

    let shown = page(&handle, &here);
    assert_eq!(
        around(&shown),
        ["Morning", "Soon", "Overnight"],
        "{}",
        rendered(&shown)
    );
    assert!(
        rendered(&shown).contains("Show all"),
        "{}",
        rendered(&shown)
    );
}

#[test]
fn show_all_is_there_from_four_items_and_not_at_three() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "around-count");
    let here = event(&handle, "Here", "2026-11-26T10:00", "2026-11-26T10:30");
    for hour in 11..14 {
        event(
            &handle,
            &format!("At {hour}"),
            &format!("2026-11-26T{hour}:00"),
            &format!("2026-11-26T{hour}:30"),
        );
    }
    let three = rendered(&page(&handle, &here));
    assert!(!three.contains("Show all"), "{three}");
    event(&handle, "At 14", "2026-11-26T14:00", "2026-11-26T14:30");
    let four = rendered(&page(&handle, &here));
    assert!(four.contains("Show all"), "{four}");
}

#[test]
fn show_all_lists_every_item_in_place_and_goes_away_and_a_new_visit_shows_three() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "around-all");
    let here = event(&handle, "Here", "2026-11-26T10:00", "2026-11-26T10:30");
    for index in 0..60 {
        let hour = index % 12 + 8;
        event(
            &handle,
            &format!("Item {index:02}"),
            &format!("2026-11-26T{hour:02}:{:02}", index % 5 * 10),
            &format!("2026-11-26T{hour:02}:{:02}", index % 5 * 10 + 5),
        );
    }
    let shown = page(&handle, &here);
    assert_eq!(around(&shown).len(), 3);
    let mut opened = last(send(&handle, &shown, tap("around:all")));
    assert_eq!(around(&opened).len(), 25, "{}", rendered(&opened));
    assert!(!rendered(&opened).contains("Show all"));
    while let Some(next) = super::paging::next_page(&opened) {
        opened = last(send(&handle, &opened, tap(&next)));
    }
    let all = around(&opened);
    assert_eq!(all.len(), 60, "{}", rendered(&opened));
    let mut unique = all.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), 60, "no item twice");
    assert_eq!(around(&page(&handle, &here)).len(), 3);
}

#[test]
fn a_record_with_only_a_date_shows_the_first_three_in_the_existing_order() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "around-dated");
    let account = command(
        &handle,
        "account.add",
        json!({ "title": "Checking", "type": "checking", "currency": "USD" }),
        "account",
    )["id"]
        .as_str()
        .expect("account")
        .to_owned();
    let txn = command(
        &handle,
        "txn.add",
        json!({ "account_id": account, "posted_on": "2026-11-26", "amount_minor": -500, "title": "Coffee" }),
        "txn",
    )["id"]
        .as_str()
        .expect("txn")
        .to_owned();
    for (title, starts) in [
        ("Late", "2026-11-26T20:00"),
        ("Early", "2026-11-26T07:00"),
        ("Noon", "2026-11-26T12:00"),
        ("Dusk", "2026-11-26T18:00"),
    ] {
        event(&handle, title, starts, &starts.replace(":00", ":30"));
    }
    let shown = open(&handle, &format!("money/txn/{txn}"));
    assert_eq!(
        around(&shown),
        ["Early", "Noon", "Dusk"],
        "{}",
        rendered(&shown)
    );
}

#[test]
fn five_hundred_notes_in_a_day_show_the_true_closest_and_page_in_order_without_gaps() {
    let dir = tempfile::tempdir().expect("tempdir");
    let day_start = centraid_vault::clock::parse_iso_ms("2026-11-26T00:00:00.000Z").expect("day");
    let clock = std::sync::Arc::new(centraid_vault::clock::FixedClock::at(day_start));
    let handle = super::room_support::phone_at(dir.path(), "around-notes", clock.clone());
    for index in 0..500 {
        command(
            &handle,
            "note.create",
            json!({ "title": format!("Note {index:03}"), "body": "a day of notes" }),
            &format!("note-{index}"),
        );
        clock.advance_ms(2 * 60_000);
    }
    let here = event(&handle, "Here", "2026-11-26T10:00", "2026-11-26T10:30");

    let shown = page(&handle, &here);
    assert_eq!(
        around(&shown),
        ["Note 299", "Note 300", "Note 301"],
        "{}",
        rendered(&shown)
    );

    let mut opened = last(send(&handle, &shown, tap("around:all")));
    assert_eq!(around(&opened).len(), 25, "one page, not the day");
    while let Some(next) = super::paging::next_page(&opened) {
        opened = last(send(&handle, &opened, tap(&next)));
    }
    let titles = around(&opened);
    let expected: Vec<String> = (0..500).map(|index| format!("Note {index:03}")).collect();
    assert_eq!(titles, expected, "every note once, in order");
}

#[test]
fn a_day_with_more_reminders_and_transactions_than_one_read_takes_still_opens() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "around-busy");
    let account = command(
        &handle,
        "account.add",
        json!({ "title": "Checking", "type": "checking", "currency": "USD" }),
        "account",
    )["id"]
        .as_str()
        .expect("account")
        .to_owned();
    for index in 0..6 {
        command(
            &handle,
            "txn.add",
            json!({ "account_id": account, "posted_on": "2026-11-26", "amount_minor": -500,
                    "title": format!("Coffee {index}") }),
            &format!("txn-{index}"),
        );
        command(
            &handle,
            "task.add",
            json!({ "title": format!("Errand {index}"), "scheduled_on": "2026-11-26" }),
            &format!("task-{index}"),
        );
    }
    let here = event(&handle, "Here", "2026-11-26T10:00", "2026-11-26T10:30");

    let shown = page(&handle, &here);
    assert_eq!(around(&shown).len(), 3, "{}", rendered(&shown));
    let mut opened = last(send(&handle, &shown, tap("around:all")));
    while let Some(next) = super::paging::next_page(&opened) {
        opened = last(send(&handle, &opened, tap(&next)));
    }
    assert_eq!(around(&opened).len(), 12, "{}", rendered(&opened));
}
