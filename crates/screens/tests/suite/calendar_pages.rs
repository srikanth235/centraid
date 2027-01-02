//! Calendar's pages: what is said when nothing is shown, the calendar that stays, the day kept
//! while the app lives, one day of a series against the series, and what one field answers for.

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::calendar as calendar_reads;
use centraid_domain::read::Args;
use serde_json::{Value, json};

use super::room_support::{
    change_flag, change_moment, change_option, change_text_seq, command, open, phone, reader,
    restarted, shown_at, tap, text,
};

fn event(handle: &centraid_core::Handle, input: Value) -> String {
    let key = input["title"].as_str().expect("a title").to_owned();
    command(handle, "event.add", input, &key)["id"]
        .as_str()
        .expect("an id")
        .to_owned()
}

fn lunch(handle: &centraid_core::Handle) -> String {
    event(
        handle,
        json!({ "title": "Lunch", "starts": "2026-11-26T12:00", "ends": "2026-11-26T13:00",
                "timing": "floating" }),
    )
}

fn grid(shown: &wire::RoomShown) -> &wire::RoomCalendarGrid {
    let Some(wire::room::State::Ready(ready)) = &shown.room.as_ref().expect("room").state else {
        panic!("not ready: {}", text(shown));
    };
    ready
        .blocks
        .iter()
        .find_map(|block| match &block.kind {
            Some(wire::room_block::Kind::CalendarGrid(grid)) => Some(grid),
            _ => None,
        })
        .expect("a calendar grid")
}

fn titles(shown: &wire::RoomShown) -> Vec<String> {
    grid(shown)
        .days
        .iter()
        .flat_map(|day| &day.items)
        .map(|item| item.title.clone())
        .collect()
}

fn calendars(handle: &centraid_core::Handle) -> Vec<calendar_reads::CalendarRow> {
    reader(handle)
        .run(&calendar_reads::CALENDARS, &Args::new())
        .expect("calendars")
        .rows
}

#[test]
fn with_every_calendar_hidden_the_page_says_so_and_a_new_event_shows_its_calendar() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "calendar-hidden");
    lunch(&handle);
    let page = open(&handle, "calendar", true);
    assert!(!text(&page).contains("All calendars are hidden"));

    let list = open(&handle, "calendar/calendars", true);
    assert!(
        text(&list).contains("Untick a calendar to hide it."),
        "{}",
        text(&list)
    );
    tap(&handle, list.instance, "section/calendars/all");
    let page = open(&handle, "calendar", true);
    assert!(
        text(&page).contains("All calendars are hidden"),
        "{}",
        text(&page)
    );
    assert!(titles(&page).is_empty());
    let shown = shown_at(
        &tap(&handle, page.instance, "calendars/show-all"),
        "calendar",
    );
    assert!(!text(&shown).contains("All calendars are hidden"));
    assert_eq!(titles(&shown), ["Lunch"]);

    let list = open(&handle, "calendar/calendars", true);
    tap(&handle, list.instance, "section/calendars/all");
    let quick = open(&handle, "calendar/quick/2026-11-26", false);
    change_text_seq(
        &handle,
        quick.instance,
        "field/quick",
        1,
        "Dentist today 15:00",
    );
    tap(&handle, quick.instance, "quick/add");
    let page = open(&handle, "calendar", true);
    assert!(titles(&page).contains(&"Dentist".to_owned()));
}

#[test]
fn the_first_calendar_offers_edit_and_says_it_stays() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "calendar-first");
    lunch(&handle);
    let first = calendars(&handle).remove(0);
    let page = text(&open(&handle, "calendar/calendars", true));
    for said in [
        format!("cal/{}/menu/edit", first.id),
        "This calendar stays".to_owned(),
    ] {
        assert!(page.contains(&said), "{said}: {page}");
    }
    let list = open(&handle, "calendar/calendars", true);
    let swiped = tap(&handle, list.instance, &format!("cal/{}/swipe", first.id));
    shown_at(&swiped, &format!("calendar/calendar/{}/edit", first.id));
    let edit = text(&open(
        &handle,
        &format!("calendar/calendar/{}/edit", first.id),
        false,
    ));
    assert!(edit.contains("This calendar stays"), "{edit}");
}

#[test]
fn a_calendar_without_a_stored_colour_is_edited_in_the_colour_it_is_drawn_in() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "calendar-colour");
    for title in ["Work", "Home", "Club", "School", "Team"] {
        command(
            &handle,
            "container.add",
            json!({ "kind": "calendar", "title": title }),
            title,
        );
    }
    lunch(&handle);
    let page = open(&handle, "calendar/calendars", true);
    let Some(wire::room::State::Ready(ready)) = &page.room.as_ref().expect("room").state else {
        panic!("not ready");
    };
    let rows: Vec<&wire::RoomRow> = ready
        .blocks
        .iter()
        .filter_map(|block| match &block.kind {
            Some(wire::room_block::Kind::Section(section)) => Some(&section.blocks),
            _ => None,
        })
        .flatten()
        .filter_map(|block| match &block.kind {
            Some(wire::room_block::Kind::Row(row)) => Some(&**row),
            _ => None,
        })
        .collect();
    let held = calendars(&handle);
    assert_eq!(rows.len(), held.len());
    for (row, calendar) in rows.iter().zip(held) {
        let mark = format!("{:?}", row.mark);
        let edit = open(
            &handle,
            &format!("calendar/calendar/{}/edit", calendar.id),
            false,
        );
        let form = format!("{:?}", edit.room);
        let chosen = form
            .split("RoomOption { id: \"")
            .skip(1)
            .find(|option| option.contains("selected: true"))
            .and_then(|option| option.split('"').next())
            .expect("a chosen colour");
        assert!(mark.contains(&format!("\"{chosen}\"")), "{chosen}: {mark}");
    }
}

#[test]
fn the_chosen_day_is_kept_while_the_app_lives() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "calendar-kept");
    lunch(&handle);
    let page = open(&handle, "calendar", true);
    let next = grid(&page).next_selector_id.clone();
    let day = grid(&shown_at(&tap(&handle, page.instance, &next), "calendar"))
        .anchor_day
        .clone();
    let list = shown_at(
        &tap(&handle, page.instance, "tab/calendars"),
        "calendar/calendars",
    );
    let back = shown_at(&tap(&handle, list.instance, "tab/calendar"), "calendar");
    assert_eq!(grid(&back).anchor_day, day);
    open(&handle, "home", true);
    let again = open(&handle, "calendar", true);
    assert_eq!(grid(&again).anchor_day, day);
    tap(&handle, again.instance, "key/today");
    open(&handle, "home", true);
    let today = open(&handle, "calendar", true);
    assert_ne!(grid(&today).anchor_day, day);

    tap(
        &handle,
        today.instance,
        &grid(&today).next_selector_id.clone(),
    );
    drop(handle);
    let handle = restarted(dir.path(), "calendar-kept-2");
    let fresh = open(&handle, "calendar", true);
    assert_ne!(grid(&fresh).anchor_day, day);
}

#[test]
fn a_day_of_a_series_leads_to_the_whole_series() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "calendar-series-edit");
    let id = event(
        &handle,
        json!({ "title": "Standup", "starts": "2026-11-26T09:00", "ends": "2026-11-26T09:30",
                "timing": "floating", "rule": "FREQ=DAILY" }),
    );
    let key = format!("calendar/event/{id}/occurrence/2026-11-27T09:00/edit");
    let form = open(&handle, &key, false);
    let page = text(&form);
    assert!(page.contains("Edit the whole series"), "{page}");
    assert!(!page.contains("Save this day"), "{page}");

    change_flag(&handle, form.instance, "field/all_day", true);
    let kept = tap(&handle, form.instance, "series/edit");
    assert!(
        text(kept.shown.last().expect("the form")).contains("Save or close this day first."),
        "{kept:?}"
    );
    change_flag(&handle, form.instance, "field/all_day", false);

    let form = open(&handle, &key, false);
    let series = tap(&handle, form.instance, "series/edit");
    let series = shown_at(&series, &format!("calendar/event/{id}/edit"));
    assert!(text(&series).contains("Standup"));
}

#[test]
fn an_end_before_the_start_is_told_under_ends() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "calendar-early-end");
    let id = lunch(&handle);
    let form = open(&handle, &format!("calendar/event/{id}/edit"), false);
    let wrong = change_moment(&handle, form.instance, "field/ends", "2026-11-26T11:00");
    let page = text(&wrong.shown[0]);
    let ends = page
        .lines()
        .find(|line| line.contains("#field/ends"))
        .expect("the Ends row");
    assert!(ends.contains("Ends before it starts."), "{ends}");
    let saved = tap(&handle, form.instance, "form/save");
    assert!(
        text(saved.shown.last().expect("the form")).contains("Ends before it starts."),
        "stays on the form"
    );
    let right = change_moment(&handle, form.instance, "field/ends", "2026-11-26T14:00");
    assert!(!text(&right.shown[0]).contains("Ends before it starts."));
}

#[test]
fn a_custom_repeat_starts_its_week_where_the_calendar_does_and_never_changes_a_number() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "calendar-custom");
    let form = open(&handle, "calendar/new/2026-11-26", false);
    let sheet = change_option(&handle, form.instance, "field/repeat", "custom");
    let page = text(&sheet.shown[0]);
    let days: Vec<usize> = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]
        .iter()
        .map(|day| page.find(&format!("\"{day}\"")).expect("a weekday"))
        .collect();
    assert!(days.windows(2).all(|pair| pair[0] < pair[1]), "{page}");

    let typed = change_text_seq(&handle, form.instance, "field/interval", 1, "99999");
    let page = text(&typed.shown[0]);
    assert!(page.contains("Enter a number from 1 to 999."), "{page}");
    let kept = tap(&handle, form.instance, "form/save");
    let page = text(kept.shown.last().expect("the sheet"));
    assert!(page.contains("Enter a number from 1 to 999."), "{page}");
    assert!(page.contains("99999"), "{page}");
}

#[test]
fn one_field_holds_the_link_to_join_wherever_it_was_stored() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "calendar-join");
    let id = event(
        &handle,
        json!({ "title": "Review", "starts": "2026-11-26T09:00", "ends": "2026-11-26T09:30",
                "timing": "floating", "url": "https://meet.example/a" }),
    );
    let page = text(&open(&handle, &format!("calendar/event/{id}"), false));
    assert_eq!(page.matches("Link to join").count(), 1, "{page}");
    let form = open(&handle, &format!("calendar/event/{id}/edit"), false);
    let more = change_flag(&handle, form.instance, "field/more", true);
    let page = text(&more.shown[0]);
    assert_eq!(page.matches("Link to join").count(), 1, "{page}");
    assert!(page.contains("https://meet.example/a"), "{page}");
    change_text_seq(
        &handle,
        form.instance,
        "field/url",
        2,
        "https://meet.example/b",
    );
    tap(&handle, form.instance, "form/save");
    let saved = reader(&handle)
        .run(&calendar_reads::BY_ID, &Args::new().text("id", &id))
        .expect("the event")
        .rows
        .remove(0);
    assert_eq!(saved.url.as_deref(), Some("https://meet.example/b"));
    assert_eq!(saved.conference_url, None);
}

#[test]
fn an_event_page_says_nothing_twice() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "calendar-plain");
    let id = lunch(&handle);
    let page = text(&open(&handle, &format!("calendar/event/{id}"), false));
    assert!(!page.contains("noun="), "{page}");
    assert!(!page.contains("fact \"Calendar\" \"Calendar\""), "{page}");
    assert!(!page.contains("No attachments"), "{page}");

    let shown = open(&handle, &format!("calendar/event/{id}"), false);
    let shared = tap(&handle, shown.instance, "menu/share");
    let sent = shared
        .effects
        .iter()
        .find_map(|effect| match &effect.kind {
            Some(wire::shell_effect::Kind::Share(share)) => Some(share.items[0].text.clone()),
            _ => None,
        })
        .expect("shared text");
    assert_eq!(sent.matches("Lunch").count(), 1, "{sent}");
}

#[test]
fn overdue_is_one_line_and_all_day_items_fold_from_the_fourth() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "calendar-fold");
    lunch(&handle);
    for (title, due) in [
        ("Pay rent", "2026-11-20"),
        ("Call the bank", "2026-11-21"),
        ("Water", "2026-11-26"),
        ("Post", "2026-11-26"),
        ("Bins", "2026-11-26"),
    ] {
        command(
            &handle,
            "task.add",
            json!({ "title": title, "due": due }),
            title,
        );
    }
    let page = open(&handle, "calendar", true);
    assert_eq!(grid(&page).overdue_label, "2 overdue reminders");
    assert_eq!(grid(&page).days[0].more_label, "");
    assert!(!titles(&page).contains(&"Pay rent".to_owned()));
    command(
        &handle,
        "task.add",
        json!({ "title": "Sweep", "due": "2026-11-26" }),
        "Sweep",
    );
    let page = open(&handle, "calendar", true);
    assert_eq!(grid(&page).days[0].more_label, "Show 2 more");
}

#[test]
fn a_birthday_from_the_phone_and_from_people_is_one_line() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "calendar-birthday");
    for (title, key) in [
        ("Ana Ruiz’s 40th Birthday", "a"),
        ("Ana Ruiz's birthday", "b"),
        ("Ana Ruiz’s birthday dinner", "c"),
        ("Leo’s birthday", "d"),
    ] {
        command(
            &handle,
            "event.add",
            json!({ "title": title, "starts": "2026-11-26", "timing": "all-day" }),
            key,
        );
    }
    command(
        &handle,
        "person.save",
        json!({ "create": true, "title": "Ana Ruiz", "contacts": [],
                "dates": [{ "kind": "birthday", "date": "1986-11-26" }] }),
        "p",
    );
    let mut said = titles(&open(&handle, "calendar", true));
    said.sort();
    assert_eq!(
        said,
        [
            "Ana Ruiz’s birthday dinner",
            "Ana Ruiz’s birthday · People",
            "Leo’s birthday"
        ]
    );
}

#[test]
fn directions_handoff_uses_only_the_event_location_on_both_phones() {
    for (platform, prefix) in [
        ("ios", "https://maps.apple.com/?daddr="),
        (
            "android",
            "https://www.google.com/maps/dir/?api=1&destination=",
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let handle = phone(dir.path(), "calendar-directions");
        let detail = |id: &str| {
            let answer = super::room_support::room_call(
                &handle,
                wire::room_request::Kind::Open(wire::RoomOpen {
                    key: format!("calendar/event/{id}"),
                    platform: platform.to_owned(),
                    tab: "home".to_owned(),
                    ..Default::default()
                }),
            );
            assert!(answer.effects.is_empty());
            super::room_support::first(answer)
        };
        let id = event(
            &handle,
            json!({
                "title": "Private meeting", "location": "City Hall & Park #9",
                "starts": "2026-11-26T09:00", "ends": "2026-11-26T09:30", "timing": "floating",
                "description": "Confidential"
            }),
        );
        let page = detail(&id);
        assert!(text(&page).contains("event/directions"), "{}", text(&page));
        let answer = tap(&handle, page.instance, "event/directions");
        let addresses: Vec<_> = answer
            .effects
            .into_iter()
            .filter_map(|effect| match effect.kind {
                Some(wire::shell_effect::Kind::OpenUrl(open)) => Some(open.url),
                _ => None,
            })
            .collect();
        assert_eq!(
            addresses,
            [format!("{prefix}City%20Hall%20%26%20Park%20%239")]
        );
        let no_location = lunch(&handle);
        assert!(!text(&detail(&no_location)).contains("event/directions"));
        let place = command(
            &handle,
            "place.add",
            json!({"title":"Studio","lat":51.5,"lon":-0.1}),
            "studio",
        )["id"]
            .clone();
        let venue = event(
            &handle,
            json!({"title":"Practice","starts":"2026-11-26T11:00","timing":"floating","place_id":place}),
        );
        let page = detail(&venue);
        assert!(text(&page).contains("Studio"));
        let directions = tap(&handle, page.instance, "event/directions");
        assert!(directions.effects.iter().any(|effect| matches!(
            &effect.kind, Some(wire::shell_effect::Kind::OpenUrl(target)) if target.url == format!("{prefix}51.5%2C-0.1")
        )));
        command(
            &handle,
            "event.edit",
            json!({"id":venue,"location":null}),
            "clear",
        );
        let cleared = text(&detail(&venue));
        assert!(
            !cleared.contains("event/directions") && !cleared.contains("Studio"),
            "{cleared}"
        );
    }
}

#[test]
fn the_link_to_join_opens_and_only_a_web_address_does() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "calendar-join-opens");
    for (title, url, opens) in [
        ("Review", "https://meet.example/a", true),
        ("Odd", "centraid://settings", false),
    ] {
        let id = event(
            &handle,
            json!({ "title": title, "starts": "2026-11-26T09:00", "ends": "2026-11-26T09:30",
                    "timing": "floating", "url": url }),
        );
        let page = open(&handle, &format!("calendar/event/{id}"), false);
        assert_eq!(text(&page).contains("link0/open"), opens, "{}", text(&page));
        let went = opens.then(|| tap(&handle, page.instance, "link0/open"));
        let address = went.and_then(|answer| {
            answer
                .effects
                .into_iter()
                .find_map(|effect| match effect.kind {
                    Some(wire::shell_effect::Kind::OpenUrl(open)) => Some(open.url),
                    _ => None,
                })
        });
        assert_eq!(address.as_deref(), opens.then_some(url));
    }
}
