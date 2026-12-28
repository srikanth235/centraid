//! A long list hands out one page at a time: once each, and again after a page that could not be read.

use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use serde_json::json;
use wire::room_block::Kind as B;

use super::promise_support::{
    command, last, open, phone, rendered, send, send_all, tap, text_change,
};

const FAILED: &str = "Couldn’t load the rest. Try again.";

fn document(handle: &Handle, number: usize) -> String {
    let name = format!("Page {number:03}.txt");
    command(
        handle,
        "document.create_text",
        json!({"title":name,"body_text":"A","media_type":"text/plain"}),
        &name,
    )["id"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[test]
fn a_new_earlier_document_keeps_a_pick_beyond_the_loaded_page_until_undo() {
    use super::promise_support::read;
    use centraid_domain::apps::docs::STARRED;
    use centraid_domain::read::Args;
    use std::collections::BTreeSet;

    let dir = tempfile::tempdir().unwrap();
    let h = phone(dir.path(), "shifted-doc");
    let ids: Vec<_> = (1..=52).map(|i| document(&h, i)).collect();
    let sorted = last(send(&h, &open(&h, "docs"), tap("sort/name-az")));
    let selecting = last(send(&h, &sorted, tap("filter/select")));
    let edge = format!("doc/{}", ids[49]);
    let picked = last(send(&h, &selecting, tap(&edge)));
    let added = document(&h, 0);
    let moved = last(send(&h, &picked, tap(&format!("doc/{}", ids[0]))));
    assert_eq!(
        moved
            .room
            .as_ref()
            .unwrap()
            .selection
            .as_ref()
            .unwrap()
            .count,
        2
    );
    let visible = rendered(&moved);
    assert!(visible.contains(&added));
    assert!(!visible.contains(&edge));
    let more = next_page(&moved).expect("the previously picked row is on the next page");
    let starred = last(send(&h, &moved, tap("selection/star")));
    let stars = || {
        read(&h, &STARRED, &Args::new())
            .into_iter()
            .map(|d| d.id)
            .collect::<BTreeSet<_>>()
    };
    assert_eq!(stars(), BTreeSet::from([ids[0].clone(), ids[49].clone()]));
    let undone = last(send(&h, &starred, tap("status/undo")));
    assert!(stars().is_empty());
    let full = last(send(&h, &undone, tap(&more)));
    let text = rendered(&full);
    let positions = std::iter::once(&added)
        .chain(&ids)
        .map(|id| text.find(&format!("doc/{id}")).unwrap());
    assert!(positions.is_sorted());
    assert!(next_page(&full).is_none());
}

#[test]
fn a_trashed_pick_is_not_kept_just_because_more_pages_exist() {
    let dir = tempfile::tempdir().unwrap();
    let h = phone(dir.path(), "removed-doc");
    let docs: Vec<_> = (1..=52).map(|i| document(&h, i)).collect();
    let sorted = last(send(&h, &open(&h, "docs"), tap("sort/name-az")));
    let selecting = last(send(&h, &sorted, tap("filter/select")));
    let picked = last(send(&h, &selecting, tap(&format!("doc/{}", docs[49]))));
    command(
        &h,
        "entity.trash",
        json!({"ids":[docs[49]]}),
        "outside-trash",
    );
    let kept = last(send(&h, &picked, tap(&format!("doc/{}", docs[0]))));
    assert!(next_page(&kept).is_some());
    assert_eq!(kept.room.unwrap().selection.unwrap().count, 1);
}

#[test]
fn a_queued_bulk_action_never_applies_only_to_the_pick_that_can_still_be_checked() {
    use super::promise_support::read;
    use centraid_domain::apps::docs::STARRED;
    use centraid_domain::read::Args;

    let dir = tempfile::tempdir().unwrap();
    let h = phone(dir.path(), "moved-beyond-check");
    let ids: Vec<_> = (1..=551).map(|i| document(&h, i)).collect();
    let sorted = last(send(&h, &open(&h, "docs"), tap("sort/name-az")));
    let selecting = last(send(&h, &sorted, tap("filter/select")));
    let first = format!("doc/{}", ids[0]);
    let one = last(send(&h, &selecting, tap(&first)));
    let both = last(send(&h, &one, tap(&format!("doc/{}", ids[49]))));
    assert_eq!(
        both.room
            .as_ref()
            .unwrap()
            .selection
            .as_ref()
            .unwrap()
            .count,
        2
    );
    command(
        &h,
        "document.edit",
        json!({"id":ids[49],"title":"Zebra.txt"}),
        "move",
    );
    let mut current = both.clone();
    for _ in 0..2000 {
        if rendered(&current).contains(&format!("doc/{}", ids[50])) {
            break;
        }
        match h.next_event(std::time::Duration::from_secs(5)) {
            Ok(Some(wire::Event {
                kind: Some(wire::event::Kind::Room(next)),
            })) if next.instance == both.instance => current = *next,
            Ok(Some(_)) => {}
            _ => break,
        }
    }
    assert!(rendered(&current).contains(&first));
    assert_eq!(
        current
            .room
            .as_ref()
            .unwrap()
            .selection
            .as_ref()
            .unwrap()
            .count,
        0
    );
    let _ = send(&h, &both, tap("selection/star"));
    assert!(read(&h, &STARRED, &Args::new()).is_empty());
    let chosen = last(send(&h, &current, tap(&first)));
    let _ = send(&h, &chosen, tap("selection/star"));
    let starred = read(&h, &STARRED, &Args::new());
    assert_eq!(starred.len(), 1);
    assert_eq!(starred[0].id, ids[0]);
}

#[test]
fn a_new_best_search_result_does_not_replace_an_existing_pick() {
    use super::promise_support::{clock, phone_at, read};
    use centraid_domain::{apps::docs::STARRED, read::Args};
    use std::collections::BTreeSet;

    let dir = tempfile::tempdir().unwrap();
    let time = clock();
    let h = phone_at(dir.path(), "search-shift", time.clone());
    let make = |title: &str| {
        time.advance_ms(1500);
        command(
            &h,
            "document.create_text",
            json!({"title":title,"body_text":"Maps","media_type":"text/plain"}),
            title,
        )["id"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let ids: Vec<_> = (1..=16)
        .map(|i| make(&format!("Harbour north {i}")))
        .collect();
    let first = super::search_rows::results_from(&h, &open(&h, "docs"), "harbour");
    let choosing = last(send(&h, &first, tap("filter/select")));
    let mut shown = last(send(&h, &choosing, tap("selection/all")));
    let visible = |s: &wire::RoomShown| {
        let text = rendered(s);
        ids.iter()
            .filter(|id| text.contains(&format!("search/hit/{id}")))
            .cloned()
            .collect::<BTreeSet<_>>()
    };
    let picks = visible(&shown);
    assert_eq!(picks.len(), 10);
    let added = make("Harbour");
    for _ in 0..200 {
        if rendered(&shown).contains(&format!("search/hit/{added}")) {
            break;
        }
        match h.next_event(std::time::Duration::from_secs(5)) {
            Ok(Some(wire::Event {
                kind: Some(wire::event::Kind::Room(next)),
            })) if next.instance == shown.instance => shown = *next,
            Ok(Some(_)) => {}
            _ => break,
        }
    }
    assert!(rendered(&shown).contains(&format!("search/hit/{added}")));
    assert_eq!(visible(&shown).len(), 9);
    assert_eq!(
        shown
            .room
            .as_ref()
            .unwrap()
            .selection
            .as_ref()
            .unwrap()
            .count,
        10
    );
    let more = next_page(&shown).unwrap();
    let loaded = last(send(&h, &shown, tap(&more)));
    assert_eq!(visible(&loaded).len(), 16);
    assert!(next_page(&loaded).is_none());
    let starred = last(send(&h, &loaded, tap("selection/star")));
    let actual = read(&h, &STARRED, &Args::new())
        .into_iter()
        .map(|row| row.id)
        .collect::<BTreeSet<_>>();
    assert_eq!(actual, picks);
    last(send(&h, &starred, tap("status/undo")));
    assert!(read(&h, &STARRED, &Args::new()).is_empty());
}

#[test]
fn late_sort_and_filter_taps_do_not_drop_a_selection_from_a_later_page() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path(), "stale-sort");
    let docs: Vec<_> = (0..52).map(|i| document(&handle, i)).collect();
    let list = open(&handle, "docs");
    let sorted = last(send(&handle, &list, tap("sort/name-az")));
    let mut view = last(send(&handle, &sorted, tap("filter/select")));
    let more = next_page(&view).expect("a second page");
    view = last(send(&handle, &view, tap(&more)));
    for id in [&docs[0], &docs[51]] {
        view = last(send(&handle, &view, tap(&format!("doc/{id}"))));
    }
    for stale in ["sort/name-za", "type/pdf", "filter/clear"] {
        let answer = send(&handle, &list, tap(stale));
        assert!(answer.shown.is_empty(), "{stale}");
    }
    view = last(send(&handle, &view, tap(&format!("doc/{}", docs[25]))));
    assert_eq!(view.room.unwrap().selection.unwrap().count, 3);
}

pub fn next_page(shown: &wire::RoomShown) -> Option<String> {
    let Some(wire::room::State::Ready(ready)) = &shown.room.as_ref()?.state else {
        return None;
    };
    ready.blocks.iter().find_map(|block| {
        let selector = match block.kind.as_ref()? {
            B::Section(section) => &section.next_page_selector_id,
            B::Trash(trash) => &trash.next_page_selector_id,
            B::PhotoGrid(grid) => &grid.next_page_selector_id,
            _ => return None,
        };
        (!selector.is_empty()).then(|| selector.clone())
    })
}

fn count(shown: &wire::RoomShown, prefix: &str) -> usize {
    rendered(shown)
        .lines()
        .filter(|line| line.trim_start().starts_with(prefix))
        .count()
}

fn containers(handle: &Handle, kind: &str, many: usize) {
    for index in 0..many {
        command(
            handle,
            "container.create",
            json!({ "kind": kind, "title": format!("Place {index:03}") }),
            &format!("{kind}-{index}"),
        );
    }
}

fn notes(handle: &Handle, many: usize) -> Vec<String> {
    (0..many)
        .map(|index| {
            command(
                handle,
                "note.create",
                json!({ "title": format!("Note {index:03}"), "body": "long list" }),
                &format!("note-{index}"),
            )["id"]
                .as_str()
                .expect("note id")
                .to_owned()
        })
        .collect()
}

/// While `run` runs the vault file cannot be opened, so every read is refused.
fn while_unreadable<R>(handle: &Handle, run: impl FnOnce() -> R) -> R {
    let path = handle
        .with_vault(|vault| Ok(vault.path().to_owned()))
        .expect("the vault path");
    let away = path.with_extension("away");
    std::fs::rename(&path, &away).expect("the vault moves away");
    let answer = run();
    std::fs::rename(&away, &path).expect("the vault comes back");
    answer
}

#[test]
fn a_page_is_handed_out_once_however_often_it_is_asked_for() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "paging-once");
    notes(&handle, 120);
    assert_three_pages_once(&handle, "notes", "row #note/");
}

#[test]
fn a_workout_page_is_consumed_once_even_when_the_last_month_changes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "workouts-page-once");
    for month in ["2026-10", "2026-11"] {
        for minute in 0..60 {
            let starts = format!("{month}-06T07:{minute:02}:00Z");
            command(
                &handle,
                "workout.log",
                json!({ "type": "run", "starts": starts, "moving_s": 30 }),
                &starts,
            );
        }
    }
    assert_three_pages_once(&handle, "health/workouts", "row #row/");
}

pub fn assert_three_pages_once(handle: &Handle, key: &str, prefix: &str) {
    let shown = open(handle, key);
    assert_eq!(count(&shown, prefix), 50, "{}", rendered(&shown));

    let asked = next_page(&shown).expect("more rows follow");
    let second = last(send(handle, &shown, tap(&asked)));
    assert_eq!(count(&second, prefix), 100);
    let again = send_all(handle, shown.instance, tap(&asked));
    assert!(again.shown.is_empty(), "the same page is not read twice");

    let third = last(send(
        handle,
        &second,
        tap(&next_page(&second).expect("a last page")),
    ));
    assert_eq!(count(&third, prefix), 120);
    assert_eq!(next_page(&third), None);
}

#[test]
fn search_pages_are_consumed_once_when_notebooks_give_way_to_notes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "paging-search-kinds");
    containers(&handle, "notebook", 10);
    for index in 0..11 {
        command(
            &handle,
            "note.create",
            json!({ "title": format!("Walk {index}"), "body": "A quiet place" }),
            &format!("walk-{index}"),
        );
    }
    let results = |mut shown: wire::RoomShown, expected: usize| {
        for _ in 0..200 {
            if count(&shown, "row #search/hit/") == expected
                && (expected == 11 || next_page(&shown).is_some())
            {
                return shown;
            }
            match handle.next_event(std::time::Duration::from_secs(10)) {
                Ok(Some(wire::Event {
                    kind: Some(wire::event::Kind::Room(next)),
                })) if next.instance == shown.instance => shown = *next,
                Ok(Some(_)) => {}
                Ok(None) | Err(_) => break,
            }
        }
        panic!("missing search results: {}", rendered(&shown));
    };
    let root = open(&handle, "notes");
    let field = last(send(&handle, &root, tap("band/search")));
    let selector = &field
        .room
        .as_ref()
        .and_then(|room| room.search.as_ref())
        .expect("search field")
        .selector_id;
    let first = results(
        last(send(&handle, &field, text_change(selector, 1, "place"))),
        0,
    );
    let asked = next_page(&first).expect("notes follow the notebooks");
    let second = results(last(send(&handle, &first, tap(&asked))), 10);
    let stale = send_all(&handle, first.instance, tap(&asked));
    assert!(
        stale.shown.is_empty(),
        "the old request reached another page"
    );
    let next = next_page(&second).expect("one note remains");
    let last_page = results(last(send(&handle, &second, tap(&next))), 11);
    assert_eq!(next_page(&last_page), None);
}

#[test]
fn a_page_that_cannot_be_read_keeps_the_rows_and_waits_for_a_tap() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "paging-failed");
    notes(&handle, 120);
    let shown = open(&handle, "notes");
    let asked = next_page(&shown).expect("more notes follow");

    let (failed, still) = while_unreadable(&handle, || {
        let failed = last(send(&handle, &shown, tap(&asked)));
        let still = last(send(&handle, &failed, tap(&asked)));
        (failed, still)
    });
    for room in [&failed, &still] {
        assert_eq!(count(room, "row #note/"), 50, "{}", rendered(room));
        assert_eq!(rendered(room).matches(FAILED).count(), 1);
        assert_eq!(next_page(room), Some(asked.clone()));
    }

    let read = last(send(&handle, &still, tap(&asked)));
    assert_eq!(count(&read, "row #note/"), 100, "one page, not two");
    assert!(!rendered(&read).contains(FAILED));
    assert_ne!(next_page(&read), Some(asked));
}

#[test]
fn trash_pages_the_same_way() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "paging-trash");
    let ids = notes(&handle, 60);
    command(&handle, "entity.trash", json!({ "ids": ids }), "trash");
    let shown = open(&handle, "notes/trash");
    let asked = next_page(&shown).expect("more follow");
    let failed = while_unreadable(&handle, || last(send(&handle, &shown, tap(&asked))));
    assert!(rendered(&failed).contains(FAILED), "{}", rendered(&failed));
    let all = last(send(&handle, &failed, tap(&asked)));
    assert_eq!(
        rendered(&all).matches("\"Note ").count(),
        60,
        "{}",
        rendered(&all)
    );
    assert_eq!(next_page(&all), None);
}

#[test]
fn the_move_sheet_pages_to_every_place() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "paging-move");
    containers(&handle, "notebook", 120);
    let note = notes(&handle, 1).remove(0);
    let places = "row #organize/move/";
    let mut shown = open(&handle, &format!("move-to/{note}"));
    assert_eq!(count(&shown, places), 51, "{}", rendered(&shown));
    let mut asked = 0;
    while let Some(next) = next_page(&shown) {
        shown = last(send(&handle, &shown, tap(&next)));
        asked += 1;
    }
    assert_eq!(count(&shown, places), 121);
    assert_eq!(asked, 2);
}

#[test]
fn a_reminder_offers_every_list() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "paging-lists");
    containers(&handle, "task_list", 120);
    let task = command(&handle, "task.add", json!({ "title": "Errand" }), "task")["id"]
        .as_str()
        .expect("task id")
        .to_owned();
    let form = open(&handle, &format!("reminders/task/{task}/edit"));
    assert_eq!(
        rendered(&form).matches("\"Place ").count(),
        120,
        "{}",
        rendered(&form)
    );
}

#[test]
fn guests_add_pages_to_the_people_already_shown() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "paging-guests");
    for index in 0..45 {
        command(
            &handle,
            "person.add",
            json!({ "title": format!("Lee {index:02}") }),
            &format!("person-{index}"),
        );
    }
    let form = open(&handle, "calendar/new/2026-12-31/1410");
    let mut shown = last(send(&handle, &form, text_change("field/guest", 1, "Lee")));
    let asked = next_page(&shown).expect("more people follow");
    shown = while_unreadable(&handle, || last(send(&handle, &shown, tap(&asked))));
    assert!(rendered(&shown).contains(FAILED), "{}", rendered(&shown));
    let mut counts = vec![count(&shown, "row #guest/person/")];
    while let Some(next) = next_page(&shown) {
        shown = last(send(&handle, &shown, tap(&next)));
        counts.push(count(&shown, "row #guest/person/"));
    }
    assert_eq!(counts, [20, 40, 45], "{}", rendered(&shown));

    let narrowed = last(send(
        &handle,
        &shown,
        text_change("field/guest", 2, "Lee 07"),
    ));
    assert_eq!(count(&narrowed, "row #guest/person/"), 1);
}

#[test]
fn a_quiet_calendar_list_reaches_a_far_event_and_then_ends() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "paging-list");
    let empty = open(&handle, "calendar");
    let lens = rendered(&empty)
        .split_whitespace()
        .find_map(|word| {
            word.strip_prefix('#')
                .filter(|id| id.ends_with("/list"))
                .map(str::to_owned)
        })
        .expect("the List view");
    let mut shown = last(send(&handle, &empty, tap(&lens)));
    command(
        &handle,
        "event.propose",
        json!({ "title": "Far away", "starts": "2027-03-20T10:00", "ends": "2027-03-20T11:00",
                "timing": "floating" }),
        "far",
    );
    shown = last(send(&handle, &shown, tap(&lens)));
    let mut asked = 0;
    while let Some(next) = next_page(&shown) {
        shown = last(send(&handle, &shown, tap(&next)));
        asked += 1;
        assert!(asked < 20, "{}", rendered(&shown));
    }
    assert!(
        rendered(&shown).contains("Far away"),
        "{}",
        rendered(&shown)
    );
    assert!(
        asked <= 10,
        "two quiet stretches cost a few doubling steps, not {asked}"
    );
}

/// Asks for every page until none follows: the last picture, and how many pages were asked for.
fn to_the_end(handle: &Handle, mut shown: wire::RoomShown) -> (wire::RoomShown, usize) {
    let mut asked = 0;
    while let Some(next) = next_page(&shown) {
        shown = last(send(handle, &shown, tap(&next)));
        asked += 1;
    }
    (shown, asked)
}

#[test]
fn every_list_of_containers_opens_and_reaches_its_last_row() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "paging-containers");
    for (kind, page, row, many) in [
        ("notebook", "notes/notebooks", "row #book/", "120 notebooks"),
        ("folder", "docs/folders", "row #folder/", "120 folders"),
        (
            "calendar",
            "calendar/calendars",
            "row #cal/",
            "121 calendars",
        ),
        ("album", "photos/collections", "shelf \"Place ", ""),
    ] {
        containers(&handle, kind, 120);
        let first = open(&handle, page);
        assert_eq!(count(&first, row), 50, "{}", rendered(&first));
        assert!(rendered(&first).contains(many), "{}", rendered(&first));
        let (all, asked) = to_the_end(&handle, first);
        let founding = usize::from(kind == "calendar");
        assert_eq!(count(&all, row), 120 + founding, "{page}");
        assert_eq!(asked, 2, "{page}");
    }
    let form = open(&handle, "calendar/new");
    let form = rendered(&form);
    for index in 0..120 {
        assert!(form.contains(&format!("\"Place {index:03}\"")), "{form}");
    }
}

#[test]
fn every_tag_and_everything_tied_to_a_note_is_reached() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "paging-tied");
    let ids = notes(&handle, 60);
    for (index, id) in ids.iter().enumerate().skip(1) {
        command(
            &handle,
            "tag.add",
            json!({ "ids": [id], "label": format!("word {index:03}") }),
            &format!("tag-{index}"),
        );
        command(
            &handle,
            "link.add",
            json!({ "a": ids[0], "b": id }),
            &format!("link-{index}"),
        );
    }
    let (tags, asked) = to_the_end(&handle, open(&handle, "notes/tags"));
    assert_eq!(count(&tags, "row #tag/"), 59, "{}", rendered(&tags));
    assert_eq!(asked, 1);

    let first = open(&handle, &format!("notes/note/{}/linked", ids[0]));
    assert_eq!(count(&first, "row #linked/"), 50, "{}", rendered(&first));
    let (details, asked) = to_the_end(&handle, first);
    assert_eq!(
        count(&details, "row #linked/"),
        59,
        "{}",
        rendered(&details)
    );
    assert_eq!(asked, 1);
    let drawn = rendered(&details);
    assert!(
        drawn.find("#link/add") > drawn.rfind("row #linked/"),
        "Link to… is the last row: {drawn}"
    );
}

#[test]
fn notes_can_page_past_a_section_made_entirely_of_stars() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "paging-stars");
    let ids = notes(&handle, 120);
    command(
        &handle,
        "flag.set",
        json!({"ids": ids, "flag":"starred"}),
        "star",
    );
    assert_three_pages_once(&handle, "notes", "row #starred/");
}

#[test]
fn today_and_calendar_reach_the_last_reminder_through_filters_and_completion() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "paging-today");
    let ids: Vec<_> = (0..120)
        .map(|i| {
            let key = format!("Work {i:03}");
            command(
                &handle,
                "task.add",
                json!({"title":key, "due":"2026-11-26"}),
                &key,
            )["id"]
                .as_str()
                .expect("task")
                .to_owned()
        })
        .collect();
    let today = "reminders/smart/today";
    let rows = "row #task/";
    assert_three_pages_once(&handle, today, rows);
    assert_three_pages_once(&handle, "calendar/reminders", rows);
    let subtitle = |page: &wire::RoomShown| {
        page.room
            .as_ref()
            .expect("room")
            .header
            .as_ref()
            .expect("header")
            .subtitle
            .clone()
    };
    let page = open(&handle, today);
    assert!(subtitle(&page).ends_with("50+ to do"));
    let page = last(send(
        &handle,
        &page,
        tap(&next_page(&page).expect("second page")),
    ));
    assert!(subtitle(&page).ends_with("100+ to do"));
    let (full, _) = to_the_end(&handle, page.clone());
    assert!(subtitle(&full).ends_with("120 to do"));
    let text = rendered(&page);
    let last_id = ids
        .iter()
        .find(|id| !text.contains(id.as_str()))
        .expect("a final-page task")
        .as_str();
    command(
        &handle,
        "flag.set",
        json!({"ids":[last_id],"flag":"starred"}),
        "star-last",
    );
    let first = open(&handle, today);
    let unfinished = last(send(
        &handle,
        &first,
        tap("reminders-filter-show-completed"),
    ));
    let stars = last(send(
        &handle,
        &unfinished,
        tap("reminders-filter-show-starred"),
    ));
    assert_eq!(count(&stars, rows), 0);
    assert!(!subtitle(&stars).contains("to do"));
    let sparse_calendar = open(&handle, "calendar/reminders");
    let (calendar_end, asked) = to_the_end(&handle, sparse_calendar);
    assert_eq!(asked, 2);
    assert_eq!(count(&calendar_end, rows), 1);
    assert!(subtitle(&calendar_end).ends_with("1 to do"));
    assert!(rendered(&calendar_end).contains(last_id));
    let stars = open(&handle, today);
    let (last_page, asked) = to_the_end(&handle, stars);
    assert_eq!(asked, 2);
    assert_eq!(count(&last_page, rows), 1);
    let done = last(send(
        &handle,
        &last_page,
        tap(&format!("task/{last_id}/check")),
    ));
    assert_eq!(count(&done, rows), 0, "{}", rendered(&done));
    assert_eq!(next_page(&done), None);
    let plain = last(send(&handle, &done, tap("reminders-filter-show-starred")));
    assert_eq!(count(&plain, rows), 119);
    for id in ids.iter().filter(|id| id.as_str() != last_id) {
        command(&handle, "task.complete", json!({"id": id}), id);
    }
    let first = open(&handle, today);
    let completed = last(send(
        &handle,
        &first,
        tap("reminders-filter-show-completed"),
    ));
    assert!(subtitle(&completed).ends_with("50+ done"));
    let (end, _) = to_the_end(&handle, completed);
    assert_eq!(count(&end, rows), 120);
    assert!(subtitle(&end).ends_with("120 done"));
    assert!(rendered(&end).contains(last_id));
}

#[test]
fn today_stops_before_unrelated_dates_and_finds_plans_across_member_zones() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "paging-planned");
    let add = |input: serde_json::Value| {
        let key = input["title"].as_str().expect("task").to_owned();
        command(&handle, "task.add", input, &key)["id"]
            .as_str()
            .expect("id")
            .to_owned()
    };
    let today = "reminders/smart/today";
    for n in 0..65 {
        add(json!({"title":format!("Tomorrow {n}"), "due":"2026-11-27T09:00"}));
        add(json!({"title":format!("Someday {n}")}));
    }
    let empty = open(&handle, today);
    assert_eq!(count(&empty, "row #task/"), 0);
    assert_eq!(next_page(&empty), None);
    let expected = [
        add(json!({"title":"Overdue","due":"2026-10-01"})),
        add(json!({"title":"All day","due":"2026-11-26","scheduled_on":"2026-11-26"})),
        add(json!({"title":"Before midnight","due":"2026-11-26T23:59"})),
        add(json!({"title":"Later deadline","due":"2028-01-15","scheduled_on":"2026-11-26"})),
        add(json!({"title":"Planned","scheduled_on":"2026-11-26"})),
        add(
            json!({"title":"Planned in Tokyo","due":"2026-11-26T15:01:00Z","zone":"Asia/Tokyo","scheduled_on":"2026-11-26"}),
        ),
    ];
    add(
        json!({"title":"Midnight in California","due":"2026-11-27T08:00:00Z","zone":"America/Los_Angeles"}),
    );
    let california = add(
        json!({"title":"California","due":"2026-11-27T07:59:00Z","zone":"America/Los_Angeles"}),
    );
    let tokyo =
        add(json!({"title":"Tomorrow in Tokyo","due":"2026-11-26T15:00:00Z","zone":"Asia/Tokyo"}));
    add(json!({"title":"Later","due":"2026-11-27"}));
    add(json!({"title":"Plan later","scheduled_on":"2026-11-27"}));
    for (zone, also) in [
        ("UTC", vec![&tokyo]),
        ("Asia/Tokyo", vec![]),
        ("America/Los_Angeles", vec![&tokyo, &california]),
    ] {
        for place in [today, "calendar/reminders"] {
            let page = last(super::room_support::room_call(
                &handle,
                wire::room_request::Kind::Open(wire::RoomOpen {
                    key: place.to_owned(),
                    tab: "home".to_owned(),
                    root: true,
                    time_zone: zone.to_owned(),
                    ..Default::default()
                }),
            ));
            let text = rendered(&page);
            assert_eq!(next_page(&page), None);
            assert_eq!(
                count(&page, "row #task/"),
                expected.len() + also.len(),
                "{zone}: {text}"
            );
            for id in expected.iter().chain(also.iter().copied()) {
                assert!(text.contains(&format!("row #task/{id} ")), "{zone}: {text}");
            }
        }
    }
}

#[test]
fn automatic_paging_never_inserts_a_batch_above_an_open_quick_entry() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "quick-rows");
    let list = command(
        &handle,
        "container.create",
        json!({"kind":"task_list","title":"Books"}),
        "books",
    )["id"]
        .as_str()
        .unwrap()
        .to_owned();
    for i in 0..61 {
        let title = format!("Borrow {i:03}");
        command(
            &handle,
            "task.add",
            json!({"title":title,"due":"2026-11-26"}),
            &title,
        );
        command(
            &handle,
            "task.add",
            json!({"title":title,"parent_id":list}),
            &format!("list-{i}"),
        );
    }
    for key in [
        "reminders/inbox/new",
        "reminders/inbox",
        "reminders/smart/today",
        &format!("reminders/list/{list}"),
    ] {
        let first = open(&handle, key);
        let editing = if key == "reminders/inbox/new" {
            first
        } else {
            assert!(next_page(&first).is_some(), "{key}");
            last(send(&handle, &first, tap("key/add")))
        };
        assert!(rendered(&editing).contains("field/quick"), "{key}");
        assert_eq!(
            next_page(&editing),
            None,
            "{key}: automatic paging can move the focused form"
        );
        let done = last(send(&handle, &editing, tap("key/done")));
        let next = next_page(&done).unwrap_or_else(|| panic!("{key} must page again after Done"));
        let end = last(send(&handle, &done, tap(&next)));
        assert!(rendered(&end).contains("Borrow 060"), "{key}");
        assert!(next_page(&end).is_none(), "{key}");
    }
}
