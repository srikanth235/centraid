//! Reminders' list pages: the bar and + every page carries, the last row of a card, a section's own
//! menu, the day a reminder was done, and what Catch up does with everything overdue.

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::reminders::{IN_LIST, LISTS_OPEN, OPEN_BY_DUE, SMART_COUNTS, day_args};
use centraid_domain::read::Args;
use serde_json::{Value, json};

use crate::promise_support::{
    command, last, open, phone, push, read, rendered, send, tap, text_change,
};

fn add(handle: &centraid_core::Handle, input: Value) -> String {
    let key = input["title"].as_str().expect("a title").to_owned();
    command(handle, "task.add", input, &key)["id"]
        .as_str()
        .expect("an id")
        .to_owned()
}

fn list(handle: &centraid_core::Handle, title: &str) -> String {
    command(
        handle,
        "container.add",
        json!({ "kind": "task_list", "title": title }),
        title,
    )["id"]
        .as_str()
        .expect("an id")
        .to_owned()
}

fn sections(shown: &wire::RoomShown) -> Vec<&wire::RoomSection> {
    match &shown.room.as_ref().expect("a room").state {
        Some(wire::room::State::Ready(ready)) => ready
            .blocks
            .iter()
            .filter_map(|block| match &block.kind {
                Some(wire::room_block::Kind::Section(section)) => Some(section),
                _ => None,
            })
            .collect(),
        other => panic!("not ready: {other:?}"),
    }
}

fn row(block: &wire::RoomBlock) -> Option<&wire::RoomRow> {
    match &block.kind {
        Some(wire::room_block::Kind::Row(row)) => Some(row),
        _ => None,
    }
}

fn header(shown: &wire::RoomShown) -> &wire::RoomHeader {
    shown
        .room
        .as_ref()
        .and_then(|room| room.header.as_ref())
        .expect("a header")
}

fn status(shown: &wire::RoomShown) -> &wire::RoomStatusLine {
    shown
        .room
        .as_ref()
        .and_then(|room| room.status_line.as_ref())
        .expect("a status")
}

#[test]
fn a_reminder_done_today_says_when_it_was_done_not_when_it_was_due() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "done-today");
    let id = add(&handle, json!({ "title": "Pay rent", "due": "2026-11-21" }));
    command(&handle, "task.complete", json!({ "id": id }), "done");
    for key in ["reminders/smart/completed", "reminders/smart/today"] {
        let page = rendered(&push(&handle, key));
        assert!(page.contains("meta=\"Completed today\""), "{key}: {page}");
        assert!(!page.contains("days ago"), "{key}: {page}");
    }
}

#[test]
fn a_tick_on_any_page_says_what_was_done_and_can_be_undone_a_repeating_one_too() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "tick-anywhere");
    let home = list(&handle, "Home");
    let once = add(
        &handle,
        json!({ "title": "Buy paint", "parent_id": home, "due": "2026-11-20" }),
    );
    let often = add(
        &handle,
        json!({ "title": "Water plants", "parent_id": home, "due": "2026-11-20", "rule": "FREQ=WEEKLY" }),
    );
    let open_now = || {
        read(&handle, &OPEN_BY_DUE, &Args::new())
            .into_iter()
            .map(|task| (task.title, task.due))
            .collect::<std::collections::BTreeSet<_>>()
    };
    let before = open_now();
    for (key, prefix) in [
        (format!("reminders/list/{home}"), "list-task"),
        ("reminders/smart/today".to_owned(), "task"),
        ("reminders/smart/all".to_owned(), "task"),
        ("reminders/catch-up".to_owned(), "task"),
    ] {
        for (id, title) in [(&once, "Buy paint"), (&often, "Water plants")] {
            let shown = push(&handle, &key);
            let done = last(send(&handle, &shown, tap(&format!("{prefix}/{id}/check"))));
            let said = status(&done);
            assert!(
                said.sentence.starts_with(&format!("“{title}” completed")),
                "{key}: {}",
                said.sentence
            );
            assert_ne!(open_now(), before, "{key}");
            send(&handle, &done, tap("status/undo"));
            assert_eq!(open_now(), before, "{key}");
        }
    }
}

#[test]
fn every_list_page_carries_the_same_bar_and_its_more() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "same-bar");
    let home = list(&handle, "Home");
    add(&handle, json!({ "title": "Buy paint", "parent_id": home }));
    add(&handle, json!({ "title": "Call Leo" }));
    for key in [
        "reminders/smart/today".to_owned(),
        "reminders/smart/scheduled".to_owned(),
        "reminders/smart/completed".to_owned(),
        "reminders/inbox".to_owned(),
        "reminders/catch-up".to_owned(),
        format!("reminders/list/{home}"),
    ] {
        let shown = push(&handle, &key);
        let band = shown
            .room
            .as_ref()
            .and_then(|room| room.band.as_ref())
            .unwrap_or_else(|| panic!("{key} has no bar"));
        assert!(band.more.is_some(), "{key}");
        assert!(header(&shown).back.is_some(), "{key}");
        let root = last(send(&handle, &shown, tap("tab/reminders")));
        assert_eq!(
            root.room.as_ref().map(|room| room.key.as_str()),
            Some("reminders"),
            "{key}"
        );
        let shown = push(&handle, &key);
        let searching = last(send(&handle, &shown, tap("band/search")));
        let field = searching
            .room
            .as_ref()
            .and_then(|room| room.search.as_ref())
            .map(|search| search.selector_id.clone())
            .unwrap_or_else(|| panic!("{key} cannot search"));
        let found = last(send(&handle, &searching, text_change(&field, 1, "paint")));
        let page = rendered(&found);
        assert!(
            page.contains("Searching…") || page.contains("search/section/"),
            "{key}: {page}"
        );
        assert!(!page.contains("Call Leo"), "{key}: {page}");
    }
}

#[test]
fn a_list_has_a_plus_in_its_header_and_new_reminder_is_the_last_row_of_its_card() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "last-row");
    let home = list(&handle, "Home");
    add(&handle, json!({ "title": "Buy paint", "parent_id": home }));
    add(&handle, json!({ "title": "Call Leo", "due": "2026-11-26" }));
    for (key, new_row) in [
        (format!("reminders/list/{home}"), "list/new"),
        ("reminders/smart/today".to_owned(), "today/new"),
        ("reminders/inbox".to_owned(), "inbox/new"),
    ] {
        let shown = push(&handle, &key);
        assert!(
            header(&shown)
                .keys
                .iter()
                .any(|key| key.role == wire::RoomKeyRole::Add as i32),
            "{key}"
        );
        let holding = sections(&shown)
            .into_iter()
            .find(|section| {
                section
                    .blocks
                    .last()
                    .and_then(row)
                    .is_some_and(|row| row.selector_id == new_row)
            })
            .unwrap_or_else(|| panic!("{key}: {}", rendered(&shown)));
        assert!(holding.blocks.len() > 1, "{key}: the row joins the card");
    }
}

#[test]
fn completed_things_have_one_menu_in_a_list_and_no_page_before_anything_is_done() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "completed-menu");
    let home = list(&handle, "Home");
    let id = add(&handle, json!({ "title": "Buy paint", "parent_id": home }));
    assert!(!rendered(&open(&handle, "reminders")).contains("smart/completed"));
    command(&handle, "task.complete", json!({ "id": id }), "done");
    assert!(rendered(&open(&handle, "reminders")).contains("smart/completed"));
    let shown = push(&handle, &format!("reminders/list/{home}"));
    let completed = sections(&shown)
        .into_iter()
        .find(|section| section.selector_id == "section/completed")
        .expect("the completed heading");
    assert!(completed.trailing.is_none());
    let offered: Vec<&str> = completed
        .menu
        .as_ref()
        .expect("its menu")
        .sections
        .iter()
        .flat_map(|section| &section.items)
        .map(|item| item.label.as_str())
        .collect();
    assert_eq!(offered, ["Show completed", "Clear completed"]);
    let shown = last(send(&handle, &shown, tap("completed/show")));
    assert!(
        rendered(&shown).contains("Buy paint"),
        "{}",
        rendered(&shown)
    );
}

#[test]
fn a_section_is_renamed_and_removed_from_its_heading_and_its_reminders_stay() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "section-menu");
    let home = list(&handle, "Home");
    let section = command(
        &handle,
        "task_list.section_add",
        json!({ "id": home, "title": "Paint" }),
        "section",
    )["section_id"]
        .as_str()
        .expect("an id")
        .to_owned();
    let paint = add(&handle, json!({ "title": "Buy paint", "parent_id": home }));
    command(
        &handle,
        "task.edit",
        json!({ "id": paint, "section_id": section }),
        "place",
    );
    let key = format!("reminders/list/{home}");
    let shown = push(&handle, &key);
    let form = last(send(
        &handle,
        &shown,
        tap(&format!("section/s/{section}/rename")),
    ));
    assert!(
        rendered(&form).contains("Rename section"),
        "{}",
        rendered(&form)
    );
    let typed = last(send(&handle, &form, text_change("field/title", 1, "Walls")));
    let renamed = last(send(&handle, &typed, tap("form/save")));
    assert!(
        sections(&renamed)
            .iter()
            .any(|section| section.heading == "Walls"),
        "{}",
        rendered(&renamed)
    );
    let removed = last(send(
        &handle,
        &renamed,
        tap(&format!("section/s/{section}/remove")),
    ));
    assert!(status(&removed).action_selector_id == "status/undo");
    assert!(
        !sections(&removed)
            .iter()
            .any(|section| section.heading == "Walls")
    );
    let tasks = read(&handle, &IN_LIST, &Args::new().text("list_id", &home));
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].section_id, None);
    let back = last(send(&handle, &removed, tap("status/undo")));
    assert!(
        sections(&back)
            .iter()
            .any(|section| section.heading == "Walls")
    );
    assert_eq!(
        read(&handle, &IN_LIST, &Args::new().text("list_id", &home))[0].section_id,
        Some(section)
    );
}

#[test]
fn catch_up_moves_everything_overdue_to_today_and_a_repeat_keeps_its_own_day() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "move-today");
    add(
        &handle,
        json!({ "title": "Buy paint", "due": "2026-11-20" }),
    );
    add(
        &handle,
        json!({ "title": "Call Leo", "due": "2026-11-21T09:30" }),
    );
    let rent = add(
        &handle,
        json!({ "title": "Pay rent", "due": "2026-11-01", "rule": "FREQ=MONTHLY" }),
    );
    let dues = || {
        read(&handle, &OPEN_BY_DUE, &Args::new())
            .into_iter()
            .map(|task| (task.title, task.due.unwrap_or_default()))
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    let before = dues();
    let done = last(send(
        &handle,
        &push(&handle, "reminders/catch-up"),
        tap("catch-up/move-today"),
    ));
    let after = dues();
    assert_eq!(after["Buy paint"], "2026-11-26");
    assert_eq!(after["Call Leo"], "2026-11-26T09:30");
    assert_eq!(after["Pay rent"], "2026-11-26");
    assert_eq!(status(&done).sentence, "3 reminders moved to today");
    send(&handle, &done, tap("status/undo"));
    assert_eq!(dues(), before);
    let again = last(send(
        &handle,
        &push(&handle, "reminders/catch-up"),
        tap("catch-up/move-today"),
    ));
    drop(again);
    command(&handle, "task.complete", json!({ "id": rent }), "paid");
    assert_eq!(dues()["Pay rent"], "2026-12-01");
}

#[test]
fn catch_up_with_nothing_overdue_says_so_kindly() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "caught-up");
    let page = rendered(&push(&handle, "reminders/catch-up"));
    assert!(page.contains("You’re all caught up."), "{page}");
    assert!(!page.contains("catch-up/complete-all"), "{page}");
}

#[test]
fn all_and_inbox_wear_different_glyphs() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "glyphs");
    add(&handle, json!({ "title": "Call Leo" }));
    let shown = open(&handle, "reminders");
    let Some(wire::room::State::Ready(ready)) = &shown.room.as_ref().expect("a room").state else {
        panic!("not ready");
    };
    let tiles = ready
        .blocks
        .iter()
        .find_map(|block| match &block.kind {
            Some(wire::room_block::Kind::CategoryGrid(grid)) => Some(&grid.tiles),
            _ => None,
        })
        .expect("the tiles");
    let all = tiles
        .iter()
        .find(|tile| tile.label == "All")
        .and_then(|tile| tile.glyph.as_ref())
        .expect("All");
    assert_ne!(all.icon, "Inbox");
}

#[test]
fn every_open_circle_counts_once_so_the_lists_add_up_to_all() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "lists-add-up");
    let errands = list(&handle, "Errands");
    let groceries = add(
        &handle,
        json!({ "title": "Groceries", "parent_id": errands }),
    );
    let rice = add(&handle, json!({ "title": "Rice", "parent_id": groceries }));
    add(
        &handle,
        json!({ "title": "Lemons", "parent_id": groceries }),
    );
    let parcel = add(&handle, json!({ "title": "Ask about the parcel" }));
    add(
        &handle,
        json!({ "title": "Find the number", "parent_id": parcel }),
    );
    command(&handle, "task.complete", json!({ "id": rice }), "rice");

    let zone = centraid_vault::time::FireZone::named("UTC").expect("UTC");
    let day = day_args(&zone, "2026-11-21").expect("a day");
    let all = read(&handle, &SMART_COUNTS, &day);
    assert_eq!((all[0].all, all[0].inbox), (4, 2));
    let lists = read(&handle, &LISTS_OPEN, &Args::new());
    assert_eq!(lists[0].open, 2);
    let page = open(&handle, &format!("reminders/list/{errands}"));
    assert_eq!(header(&page).subtitle, "2 to do");
}

#[test]
fn a_zoned_reminder_stays_on_the_members_day_across_the_tile_home_and_today() {
    for (phone_zone, source_zone, due, midnight) in [
        (
            "America/New_York",
            "Asia/Kolkata",
            "2026-11-27T04:59:00Z",
            "2026-11-27T05:00:00Z",
        ),
        (
            "Asia/Kolkata",
            "America/New_York",
            "2026-11-26T18:29:00Z",
            "2026-11-26T18:30:00Z",
        ),
    ] {
        let dir = tempfile::tempdir().expect("dir");
        let handle = phone(dir.path(), "today-across-zones");
        add(
            &handle,
            json!({"title":"Late call","zone":source_zone,"due":due}),
        );
        add(
            &handle,
            json!({"title":"Midnight call","zone":source_zone,"due":midnight}),
        );
        add(&handle, json!({"title":"Tea","due":"2026-11-26T22:30"}));
        let show = |key: &str| {
            let response = crate::room_support::room_call(
                &handle,
                wire::room_request::Kind::Open(wire::RoomOpen {
                    key: key.to_owned(),
                    tab: "home".to_owned(),
                    root: true,
                    time_zone: phone_zone.to_owned(),
                    ..Default::default()
                }),
            );
            rendered(&last(response))
        };
        let home = show("home");
        assert!(
            home.contains("count=\"2 today\"")
                && home.contains("Late call")
                && !home.contains("Midnight call"),
            "{phone_zone}: {home}"
        );
        let root = show("reminders");
        assert!(
            root.contains("tile \"Today\" count=\"2\""),
            "{phone_zone}: {root}"
        );
        let today = show("reminders/smart/today");
        assert!(
            today.contains("2 to do")
                && today.contains("\"Late call\" meta=\"23:59\"")
                && !today.contains("Midnight call"),
            "{phone_zone}: {today}"
        );
        assert!(
            today.find("Tea").expect("floating time")
                < today.find("Late call").expect("zoned time")
        );
    }
}

#[test]
fn today_runs_by_the_hour_and_offers_no_order_it_cannot_keep() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "today-by-hour");
    for (title, due) in [
        ("Later", "2026-11-21T11:00"),
        ("Sooner", "2026-11-21T09:30"),
    ] {
        add(&handle, json!({ "title": title, "due": due }));
    }
    let page = rendered(&open(&handle, "reminders/smart/today"));
    let at = |title: &str| page.find(&format!("\"{title}\"")).expect(title);
    assert!(at("Sooner") < at("Later"), "{page}");
    assert!(!page.contains("sort-manual"), "{page}");
}

fn selection(shown: &wire::RoomShown) -> &wire::RoomSelection {
    shown
        .room
        .as_ref()
        .and_then(|room| room.selection.as_ref())
        .filter(|bar| bar.on)
        .expect("selection")
}

#[test]
fn a_reminder_selected_from_calendar_shows_actions_and_can_return_to_its_list() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "calendar-reminder-select");
    let first = add(&handle, json!({"title": "Milk", "due": "2026-11-25"}));
    add(&handle, json!({"title": "Tea", "due": "2026-11-26"}));
    let page = open(&handle, "calendar/reminders");
    let select = format!("task/{first}/menu/select");
    assert!(rendered(&page).contains(&select));
    let picked = last(send(&handle, &page, tap(&select)));
    assert_eq!(selection(&picked).count, 1);
    assert!(
        selection(&picked)
            .actions
            .iter()
            .any(|item| item.enabled && item.selector_id == "selection/trash")
    );
    let all = last(send(&handle, &picked, tap("selection/all")));
    assert_eq!(selection(&all).count, 2);
    let done = last(send(&handle, &all, tap("selection/done")));
    let room = done.room.expect("the list");
    assert_eq!(room.key, "calendar/reminders");
    assert!(!room.selection.is_some_and(|selection| selection.on));
}

#[test]
fn today_selects_only_loaded_ids_until_the_last_page_and_undo_restores_the_same_set() {
    use super::paging::next_page;
    use super::row_select::select_all_label;
    use centraid_domain::apps::entity::STARRED;
    use std::collections::BTreeSet;

    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "today-loaded-selection");
    for n in 0..120 {
        add(
            &handle,
            json!({"title": format!("Errand {n}"), "due": "2026-11-26"}),
        );
    }
    let select = || {
        let page = open(&handle, "reminders/smart/today");
        last(send(&handle, &page, tap("filter/select")))
    };
    let first = select();
    assert_eq!(select_all_label(&first), "Select loaded items");
    let loaded: BTreeSet<_> = sections(&first)
        .into_iter()
        .flat_map(|section| &section.blocks)
        .filter_map(row)
        .map(|row| {
            row.selector_id
                .strip_prefix("task/")
                .expect("a task")
                .to_owned()
        })
        .collect();
    assert_eq!(loaded.len(), 50);
    let picked = last(send(&handle, &first, tap("selection/all")));
    assert_eq!(selection(&picked).count, 50);
    let starred = last(send(&handle, &picked, tap("selection/star")));
    let stars = || {
        read(&handle, &STARRED, &Args::new().text("kind", "task"))
            .into_iter()
            .map(|item| item.id)
            .collect::<BTreeSet<_>>()
    };
    assert_eq!(stars(), loaded);
    assert_eq!(status(&starred).action_selector_id, "status/undo");
    send(&handle, &starred, tap("status/undo"));
    assert!(stars().is_empty());

    let mut page = select();
    for (total, label) in [(100, "Select loaded items"), (120, "Select all")] {
        page = last(send(
            &handle,
            &page,
            tap(&next_page(&page).expect("next page")),
        ));
        assert_eq!(select_all_label(&page), label);
        page = last(send(&handle, &page, tap("selection/all")));
        assert_eq!(selection(&page).count, total);
    }
    assert!(next_page(&page).is_none());
}

#[test]
fn a_list_keeps_visible_subtasks_selected_and_excludes_hidden_completed_ones() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "list-select-children");
    let home = list(&handle, "Errands");
    let parent = add(&handle, json!({ "title": "Market", "parent_id": home }));
    let child = add(&handle, json!({ "title": "Peas", "parent_id": parent }));
    let done = add(&handle, json!({ "title": "Milk", "parent_id": parent }));
    command(&handle, "task.complete", json!({ "id": done }), "done");
    let page = open(&handle, &format!("reminders/list/{home}"));
    let picked = last(send(
        &handle,
        &page,
        tap(&format!("list-sub/{child}/menu/select")),
    ));
    assert_eq!(selection(&picked).count, 1);
    assert!(
        selection(&picked)
            .actions
            .iter()
            .any(|item| item.selector_id == "selection/star" && item.label == "Star")
    );
    let all = last(send(&handle, &picked, tap("selection/all")));
    assert_eq!(selection(&all).count, 2);
    let page = last(send(&handle, &all, tap("selection/done")));
    let shown = last(send(&handle, &page, tap("reminders-filter-show-completed")));
    let picking = last(send(&handle, &shown, tap("filter/select")));
    let all = last(send(&handle, &picking, tap("selection/all")));
    assert_eq!(selection(&all).count, 3);
}

#[test]
fn a_pick_moved_past_the_today_page_must_still_match_the_starred_filter() {
    let dir = tempfile::tempdir().unwrap();
    let h = phone(dir.path(), "moved-reminder");
    let first = add(&h, json!({"title":"Rent","due":"2026-11-12"}));
    let edge = add(&h, json!({"title":"Bills","due":"2026-11-21"}));
    command(
        &h,
        "flag.set",
        json!({"ids":[first,edge],"flag":"starred"}),
        "stars",
    );
    let shown = open(&h, "reminders/smart/today");
    let filtered = last(send(&h, &shown, tap("reminders-filter-show-starred")));
    let choosing = last(send(&h, &filtered, tap("filter/select")));
    let picked = last(send(&h, &choosing, tap(&format!("task/{edge}"))));
    for i in 0..51 {
        add(
            &h,
            json!({"title":format!("Arrival {i}"),"due":"2026-11-18"}),
        );
    }
    let shifted = last(send(&h, &picked, tap(&format!("task/{first}"))));
    assert!(!rendered(&shifted).contains(&edge));
    assert_eq!(selection(&shifted).count, 2);
    command(
        &h,
        "flag.clear",
        json!({"id":edge,"flag":"starred"}),
        "clear",
    );
    let none = last(send(&h, &shifted, tap(&format!("task/{first}"))));
    assert_eq!(selection(&none).count, 0);
}

#[test]
fn today_selects_completed_rows_and_never_selects_filtered_out_tasks() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "today-select-completed");
    for title in ["Pay rent", "Bake bread"] {
        add(&handle, json!({ "title": title, "due": "2026-11-21" }));
    }
    let done = add(
        &handle,
        json!({ "title": "Collect parcel", "due": "2026-11-21" }),
    );
    command(&handle, "task.complete", json!({ "id": done }), "done");
    command(
        &handle,
        "flag.set",
        json!({ "ids": [done], "flag": "starred" }),
        "star",
    );
    let page = open(&handle, "reminders/smart/today");
    let filtered = last(send(&handle, &page, tap("reminders-filter-show-starred")));
    let picking = last(send(&handle, &filtered, tap("filter/select")));
    let all = last(send(&handle, &picking, tap("selection/all")));
    assert_eq!(selection(&all).count, 1);
    let none = last(send(&handle, &all, tap(&format!("task/{done}"))));
    assert_eq!(selection(&none).count, 0);
    let page = last(send(&handle, &none, tap("selection/done")));
    let picked = last(send(
        &handle,
        &page,
        tap(&format!("task/{done}/menu/select")),
    ));
    assert_eq!(selection(&picked).count, 1);
}

#[test]
fn a_list_and_task_show_the_same_subtasks_across_pages() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "many-subtasks");
    let home = list(&handle, "Shopping");
    let parent = add(&handle, json!({"title":"Market","parent_id":home}));
    for i in 0..201 {
        add(
            &handle,
            json!({"title":format!("Item {i:03}"),"parent_id":parent}),
        );
    }
    let list = open(&handle, &format!("reminders/list/{home}"));
    let task = open(&handle, &format!("reminders/task/{parent}"));
    for page in [&list, &task] {
        let body = rendered(page);
        for i in 0..201 {
            assert!(
                body.contains(&format!("Item {i:03}")),
                "missing subtask {i}"
            );
        }
    }
}

#[test]
fn more_than_a_hundred_tags_in_one_batch_leave_every_reminder_in_today() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "many-task-tags");
    let ids: Vec<_> = (0..10)
        .map(|i| {
            add(
                &handle,
                json!({"title":format!("Parcel {i}"),"due":"2026-11-26"}),
            )
        })
        .collect();
    for i in 0..11 {
        let label = format!("Group{i}");
        command(&handle, "tag.add", json!({"ids":ids,"label":label}), &label);
    }
    let today = rendered(&open(&handle, "reminders/smart/today"));
    for id in ids {
        assert!(today.contains(&format!("row #task/{id} ")));
    }
}

fn edit_choice(
    handle: &centraid_core::Handle,
    shown: &wire::RoomShown,
    selector: &str,
    seq: u64,
    value: wire::room_change::Value,
) -> wire::RoomShown {
    last(send(
        handle,
        shown,
        wire::room_event::Kind::Change(wire::RoomChange {
            selector_id: selector.to_owned(),
            seq,
            value: Some(value),
        }),
    ))
}

fn alert_minutes(handle: &centraid_core::Handle, id: &str) -> Vec<i64> {
    use centraid_domain::apps::reminders::REMINDERS;
    read(handle, &REMINDERS, &Args::new().text("task_id", id))
        .into_iter()
        .map(|alert| alert.offset_min)
        .collect()
}

#[test]
fn editing_a_date_or_one_alert_preserves_the_leads_beyond_the_two_menus() {
    use centraid_domain::apps::reminders::BY_ID;
    use wire::room_change::Value::{Moment, Option as Pick};
    let leads = [0, 60, 1440, 2880];
    for (field, value, expected) in [
        (
            "field/due",
            Moment("2027-03-01T10:30".into()),
            leads.to_vec(),
        ),
        (
            "field/alert2/choice",
            Pick("30".into()),
            vec![0, 30, 1440, 2880],
        ),
        (
            "field/alert2/choice",
            Pick("none".into()),
            vec![0, 1440, 2880],
        ),
        (
            "field/alert2/choice",
            Pick("1440".into()),
            vec![0, 1440, 2880],
        ),
        ("field/alert/choice", Pick("none".into()), vec![]),
        ("field/due", Moment(String::new()), vec![]),
    ] {
        let dir = tempfile::tempdir().expect("dir");
        let h = phone(dir.path(), "edit-alerts");
        let id = add(
            &h,
            json!({"title":"Paint","due":"2027-02-01T09:00","reminders":leads}),
        );
        let task = || read(&h, &BY_ID, &Args::new().text("id", &id)).remove(0);
        let before = task();
        let expected_due = match &value {
            Moment(date) => (!date.is_empty()).then(|| date.clone()),
            _ => before.due.clone(),
        };
        let detail = open(&h, &format!("reminders/task/{id}"));
        let editor = last(send(&h, &detail, tap("key/edit")));
        let editor = edit_choice(&h, &editor, field, 1, value);
        let saved = last(send(&h, &editor, tap("form/save")));
        assert_eq!(status(&saved).action_selector_id, "status/undo", "{field}");
        assert_eq!(task().due, expected_due, "{field}");
        assert_eq!(alert_minutes(&h, &id), expected, "{field}");
        let undone = last(send(&h, &saved, tap("status/undo")));
        assert!(!status(&undone).refused);
        assert_eq!(task(), before);
        assert_eq!(alert_minutes(&h, &id), leads);
    }
}

#[test]
fn one_undo_restores_the_whole_reminder_edit_including_the_list_section_and_star() {
    use centraid_domain::apps::entity::REVISION_HEAD;
    use wire::room_change::Value::{Flag, Option as Pick};
    let leads: Vec<i64> = (0..20).map(|hour| hour * 60).collect();
    for (rename, move_to_list, star) in [
        (true, true, true),
        (true, true, false),
        (true, false, true),
        (false, true, true),
        (true, false, false),
        (false, true, false),
        (false, false, true),
    ] {
        let dir = tempfile::tempdir().expect("dir");
        let h = phone(dir.path(), "edit-undo");
        let home = list(&h, "Home");
        let work = list(&h, "Work");
        let section = command(
            &h,
            "task_list.section_add",
            json!({"id":home,"title":"Walls"}),
            "walls",
        );
        let id = add(
            &h,
            json!({"title":"Buy paint","parent_id":home,"section_id":section["section_id"],
                   "due":"2027-02-01T09:00","reminders":leads}),
        );
        let task = || read(&h, &OPEN_BY_DUE, &Args::new()).remove(0);
        let history = || read(&h, &REVISION_HEAD, &Args::new().text("id", &id)).remove(0);
        let before = task();
        let detail = open(&h, &format!("reminders/task/{id}"));
        let mut editor = last(send(&h, &detail, tap("key/edit")));
        if rename {
            editor = last(send(
                &h,
                &editor,
                text_change("field/title", 1, "Buy primer"),
            ));
        }
        if move_to_list {
            editor = edit_choice(&h, &editor, "field/parent_id/choice", 2, Pick(work.clone()));
        }
        if star {
            editor = edit_choice(&h, &editor, "field/star", 3, Flag(true));
        }
        let saved = last(send(&h, &editor, tap("form/save")));
        assert_eq!(status(&saved).action_selector_id, "status/undo");
        let changed = task();
        assert_eq!(
            changed.title,
            if rename { "Buy primer" } else { "Buy paint" }
        );
        assert_eq!(
            changed.parent_id.as_ref(),
            Some(if move_to_list { &work } else { &home })
        );
        assert_eq!(changed.section_id.is_none(), move_to_list);
        assert_eq!(changed.starred_at.is_some(), star);
        assert_eq!(alert_minutes(&h, &id), leads);
        let revision = i64::from(rename || move_to_list);
        assert_eq!((history().seq, history().count), (revision, revision));
        let undone = last(send(&h, &saved, tap("status/undo")));
        assert!(!status(&undone).refused);
        assert_eq!(task(), before);
        assert_eq!(alert_minutes(&h, &id), leads);
        assert_eq!(history().count, 0);
    }
}

#[test]
fn a_removed_destination_leaves_the_whole_edit_unsaved_and_the_editor_can_retry() {
    use wire::room_change::Value::{Flag, Option as Pick};
    let dir = tempfile::tempdir().expect("dir");
    let h = phone(dir.path(), "retry-edit");
    let home = list(&h, "Home");
    let work = list(&h, "Work");
    let id = add(
        &h,
        json!({"title":"Paint","parent_id":home,"due":"2027-02-01T09:00"}),
    );
    command(&h, "flag.set", json!({"id":id,"flag":"starred"}), "star");
    let task = || read(&h, &OPEN_BY_DUE, &Args::new()).remove(0);
    let before = task();
    let detail = open(&h, &format!("reminders/task/{id}"));
    let editor = last(send(&h, &detail, tap("key/edit")));
    let editor = last(send(&h, &editor, text_change("field/title", 1, "Primer")));
    let editor = edit_choice(&h, &editor, "field/parent_id/choice", 2, Pick(work.clone()));
    let editor = edit_choice(&h, &editor, "field/star", 3, Flag(false));
    command(&h, "entity.trash", json!({"ids":[work]}), "remove");
    let refused = last(send(&h, &editor, tap("form/save")));
    assert!(status(&refused).refused);
    assert!(status(&refused).action_selector_id.is_empty());
    assert_eq!(task(), before);
    let retry = edit_choice(
        &h,
        &refused,
        "field/parent_id/choice",
        4,
        Pick(String::new()),
    );
    let saved = last(send(&h, &retry, tap("form/save")));
    assert_eq!(task().title, "Primer");
    assert_eq!(task().parent_id, None);
    assert_eq!(task().starred_at, None);
    let undone = last(send(&h, &saved, tap("status/undo")));
    assert!(!status(&undone).refused);
    assert_eq!(task(), before);
}

fn task_fact<'a>(page: &'a wire::RoomShown, label: &str) -> &'a wire::RoomFact {
    let Some(wire::room::State::Ready(ready)) = &page.room.as_ref().expect("detail").state else {
        panic!("expected a reminder");
    };
    ready
        .blocks
        .iter()
        .find_map(|block| match &block.kind {
            Some(wire::room_block::Kind::Facts(card)) => {
                card.facts.iter().find(|fact| fact.label == label)
            }
            _ => None,
        })
        .expect("a reminder fact")
}

fn choose_due(
    h: &centraid_core::Handle,
    page: &wire::RoomShown,
    seq: u64,
    day: &str,
) -> wire::RoomShown {
    let fact = task_fact(page, "Due");
    assert!(fact.moment.is_some());
    edit_choice(
        h,
        page,
        &fact.open_selector_id,
        seq,
        wire::room_change::Value::Moment(day.to_owned()),
    )
}

#[test]
fn changing_only_the_day_keeps_wall_time_zone_all_alerts_and_the_scheduled_day() {
    use centraid_domain::apps::{
        entity::MARKS,
        reminders::{BY_ID, REMINDERS},
    };
    let leads: Vec<i64> = (0..20).map(|hour| hour * 60).collect();
    for (wall, zone, expected) in [
        ("2027-03-13", None, "2027-03-15"),
        ("2027-03-13T09:15", None, "2027-03-15T09:15"),
        (
            "2027-03-13T09:15",
            Some("America/New_York"),
            "2027-03-15T13:15:00.000Z",
        ),
    ] {
        let dir = tempfile::tempdir().expect("dir");
        let h = phone(dir.path(), "move-day");
        let id = add(
            &h,
            json!({"title":"Paint","description":"Keep","priority":5,"due":wall,"zone":zone,"scheduled_on":"2027-02-11","reminders":leads}),
        );
        command(
            &h,
            "flag.set",
            json!({"id":id,"flag":"archived"}),
            "archive",
        );
        let task = || read(&h, &BY_ID, &Args::new().text("id", &id)).remove(0);
        let alerts = || read(&h, &REMINDERS, &Args::new().text("task_id", &id));
        let fires = || {
            h.with_vault(|vault| {
                Ok(vault.read(|conn| centraid_vault::alerts::next(conn, "0000", "0000", 21))?)
            })
            .expect("scheduled alerts")
            .into_iter()
            .map(|alert| alert.fire_key)
            .collect::<Vec<_>>()
        };
        let before = task();
        let alert_rows = alerts();
        assert_eq!(alert_rows.len(), leads.len());
        let detail = open(&h, &format!("reminders/task/{id}"));
        let moment = task_fact(&detail, "Due").moment.as_ref().expect("picker");
        assert_eq!(moment.value, wall);
        assert_eq!(moment.zone, zone.unwrap_or_default());
        assert!(moment.clearable);
        let saved = choose_due(&h, &detail, 1, "2027-03-15");
        assert_eq!(saved.instance, detail.instance);
        assert_eq!(status(&saved).action_selector_id, "status/undo");
        let mut after = before.clone();
        after.due = Some(expected.to_owned());
        assert_eq!(task(), after);
        assert_eq!(alerts(), alert_rows);
        let moved = fires();
        assert_eq!(moved.len(), leads.len());
        let (first_fire, last_fire) = match (wall.len(), zone) {
            (_, Some(_)) => ("2027-03-14T18:15:00.000Z", "2027-03-15T13:15:00.000Z"),
            (10, _) => ("2027-03-14T14:00", "2027-03-15T09:00"),
            _ => ("2027-03-14T14:15", "2027-03-15T09:15"),
        };
        assert_eq!(moved[0], first_fire);
        assert_eq!(moved[leads.len() - 1], last_fire);
        let cleared = choose_due(&h, &saved, 2, "");
        assert_eq!(status(&cleared).action_selector_id, "status/undo");
        assert_eq!(task().due, None);
        assert_eq!(task().zone, None);
        assert!(alerts().is_empty());
        assert!(fires().is_empty());
        let restored = last(send(&h, &cleared, tap("status/undo")));
        assert_eq!(fires(), moved);
        assert!(!status(&restored).refused);
        assert_eq!(task(), after);
        assert_eq!(alert_minutes(&h, &id), leads);
        assert!(read(&h, &MARKS, &Args::new().text("id", &id))[0].archived);
    }
}

#[test]
fn due_none_and_repeated_picks_in_one_detail_never_replay_an_old_choice() {
    use centraid_domain::apps::{entity::REVISION_HEAD, reminders::BY_ID};
    let dir = tempfile::tempdir().expect("dir");
    let h = phone(dir.path(), "pick-day");
    let id = add(&h, json!({"title":"Paint"}));
    let task = || read(&h, &BY_ID, &Args::new().text("id", &id)).remove(0);
    let head = || read(&h, &REVISION_HEAD, &Args::new().text("id", &id)).remove(0);
    let detail = open(&h, &format!("reminders/task/{id}"));
    let none = task_fact(&detail, "Due");
    assert_eq!(none.value, "None");
    let moment = none.moment.as_ref().expect("picker");
    assert!(moment.value.is_empty() && !moment.clearable);
    assert_eq!(moment.kind, wire::RoomMomentKind::Day as i32);
    let unchanged = choose_due(&h, &detail, 1, "");
    assert!(crate::room_support::status_of(&unchanged).is_none());
    assert_eq!(head().count, 0);
    let first = choose_due(&h, &unchanged, 2, "2027-02-21");
    let first_value = task();
    assert_eq!(first_value.due.as_deref(), Some("2027-02-21"));
    assert_eq!(first_value.due_timing.as_deref(), Some("all-day"));
    let same = choose_due(&h, &first, 3, "2027-02-21");
    assert_eq!(head().count, 1);
    let second = choose_due(&h, &same, 4, "2027-02-25");
    assert_eq!(second.instance, detail.instance);
    assert_ne!(
        task_fact(&first, "Due").open_selector_id,
        task_fact(&second, "Due").open_selector_id
    );
    assert_eq!(task().due.as_deref(), Some("2027-02-25"));
    assert_eq!(head().count, 2);
    let undone = last(send(&h, &second, tap("status/undo")));
    assert_eq!(task(), first_value);
    assert_eq!(head().count, 1);
    let stale = edit_choice(
        &h,
        &undone,
        &none.open_selector_id,
        5,
        wire::room_change::Value::Moment("2030-01-01".into()),
    );
    assert!(status(&stale).refused);
    assert_eq!(task(), first_value);
    assert_eq!(head().count, 1);
    let invalid = choose_due(&h, &stale, 6, "2027-02-29");
    assert!(status(&invalid).refused);
    assert_eq!(task(), first_value);
}

#[test]
fn an_open_date_picker_cannot_overwrite_a_newer_edit_or_change_a_trashed_reminder() {
    use centraid_domain::apps::reminders::BY_ID;
    for trashed in [true, false] {
        let dir = tempfile::tempdir().expect("dir");
        let h = phone(dir.path(), "old-day");
        let id = add(
            &h,
            json!({"title":"Paint","due":"2027-02-03T08:15","reminders":[5,15]}),
        );
        let task = || read(&h, &BY_ID, &Args::new().text("id", &id)).remove(0);
        let detail = open(&h, &format!("reminders/task/{id}"));
        let mut expected = task();
        if trashed {
            command(&h, "entity.trash", json!({"ids":[id]}), "trash");
        } else {
            command(
                &h,
                "task.edit",
                json!({"id":id,"title":"Prime"}),
                "external",
            );
            expected.title = "Prime".into();
        }
        let refused = choose_due(&h, &detail, 1, "2027-02-09");
        if trashed {
            assert!(matches!(
                refused.room.as_ref().expect("missing task").state,
                Some(wire::room::State::Failed(_))
            ));
            command(&h, "entity.restore", json!({"id":id}), "restore");
        } else {
            assert!(status(&refused).refused);
        }
        assert_eq!(task(), expected);
        assert_eq!(alert_minutes(&h, &id), [5, 15]);
    }
}

#[test]
fn a_repeat_opens_the_existing_form_at_the_tapped_field_and_needs_save() {
    use centraid_domain::apps::reminders::BY_ID;
    for (label, focus) in [("Due", "field/due"), ("Repeat", "field/repeat")] {
        let dir = tempfile::tempdir().expect("dir");
        let h = phone(dir.path(), "edit-repeat");
        let id = add(
            &h,
            json!({"title":"Paint","due":"2027-02-03T08:15","rule":"FREQ=WEEKLY","reminders":[0,60,120]}),
        );
        let task = || read(&h, &BY_ID, &Args::new().text("id", &id)).remove(0);
        let before = task();
        let detail = open(&h, &format!("reminders/task/{id}"));
        let fact = task_fact(&detail, label);
        assert!(fact.moment.is_none());
        let editor = last(send(&h, &detail, tap(&fact.open_selector_id)));
        let room = editor.room.as_ref().expect("form");
        assert_eq!(room.key, format!("reminders/task/{id}/edit"));
        let Some(wire::room::State::Ready(ready)) = &room.state else {
            panic!("expected editor")
        };
        let form = ready
            .blocks
            .iter()
            .find_map(|block| match &block.kind {
                Some(wire::room_block::Kind::Form(form)) => Some(form),
                _ => None,
            })
            .expect("form");
        assert_eq!(
            form.fields
                .iter()
                .filter(|f| f.focused)
                .map(|f| f.selector_id.as_str())
                .collect::<Vec<_>>(),
            [focus]
        );
        let edited = edit_choice(
            &h,
            &editor,
            "field/due",
            1,
            wire::room_change::Value::Moment("2027-03-06T09:15".into()),
        );
        assert_eq!(task(), before);
        last(send(&h, &edited, tap("form/save")));
        assert_eq!(task().due.as_deref(), Some("2027-03-06T09:15"));
        assert_eq!(task().rule, before.rule);
        assert_eq!(alert_minutes(&h, &id), [0, 60, 120]);
    }
}

#[test]
fn a_skipped_hour_refuses_the_move_and_a_valid_minute_saves_once() {
    use centraid_domain::apps::reminders::BY_ID;
    let dir = tempfile::tempdir().expect("dir");
    let h = phone(dir.path(), "gap");
    let id = add(
        &h,
        json!({"title":"Call","due":"2027-03-13T02:30","zone":"America/New_York","reminders":[0,15]}),
    );
    let task = || read(&h, &BY_ID, &Args::new().text("id", &id)).remove(0);
    let before = task();
    let detail = open(&h, &format!("reminders/task/{id}"));
    let refused = choose_due(&h, &detail, 1, "2027-03-14");
    assert!(status(&refused).refused);
    assert_eq!(task(), before);
    let saved = choose_due(&h, &refused, 2, "2027-03-14T03:45");
    assert_eq!(task().due.as_deref(), Some("2027-03-14T07:45:00.000Z"));
    assert_eq!(task().zone, before.zone);
    assert_eq!(alert_minutes(&h, &id), [0, 15]);
    let undone = last(send(&h, &saved, tap("status/undo")));
    assert!(!status(&undone).refused);
    assert_eq!(task(), before);
}

#[test]
fn moving_a_zoned_date_preserves_seconds_and_milliseconds_through_dst() {
    use centraid_domain::apps::reminders::BY_ID;
    for (from, pick, expected, repeating) in [
        (
            "2027-03-13T14:15:37.625Z",
            "2027-03-15",
            "2027-03-15T13:15:37.625Z",
            false,
        ),
        (
            "2027-03-13T14:15:37.625Z",
            "2027-03-15T09:15",
            "2027-03-15T13:15:37.625Z",
            true,
        ),
        (
            "2027-03-13T14:15:37.625Z",
            "2027-03-15T09:45",
            "2027-03-15T13:45:00.000Z",
            true,
        ),
        (
            "2027-11-06T05:30:42.000Z",
            "2027-11-07",
            "2027-11-07T05:30:42.000Z",
            false,
        ),
        (
            "2027-11-07T06:30:00.125Z",
            "2027-11-08",
            "2027-11-08T06:30:00.125Z",
            false,
        ),
    ] {
        let dir = tempfile::tempdir().expect("dir");
        let h = phone(dir.path(), "precise-day");
        let id = add(
            &h,
            json!({"title":"Call","due":from,"zone":"America/New_York","reminders":[0,15], "rule":repeating.then_some("FREQ=WEEKLY")}),
        );
        let task = || read(&h, &BY_ID, &Args::new().text("id", &id)).remove(0);
        let fires = || {
            h.with_vault(|vault| {
                Ok(vault.read(|conn| centraid_vault::alerts::next(conn, "0000", "0000", 3))?)
            })
            .expect("scheduled alerts")
            .into_iter()
            .map(|alert| alert.fire_key)
            .collect::<Vec<_>>()
        };
        let original_fires = fires();
        let before = task();
        assert_eq!(before.due.as_deref(), Some(from));
        let detail = open(&h, &format!("reminders/task/{id}"));
        let saved = if repeating {
            let selector = &task_fact(&detail, "Due").open_selector_id;
            let form = last(send(&h, &detail, tap(selector)));
            let edited = edit_choice(
                &h,
                &form,
                "field/due",
                1,
                wire::room_change::Value::Moment(pick.into()),
            );
            last(send(&h, &edited, tap("form/save")))
        } else {
            choose_due(&h, &detail, 1, pick)
        };
        assert_eq!(status(&saved).action_selector_id, "status/undo");
        let mut after = before.clone();
        after.due = Some(expected.to_owned());
        assert_eq!(task().due, after.due, "{from} → {pick}");
        assert_eq!(task(), after);
        assert_eq!(alert_minutes(&h, &id), [0, 15]);
        let early = centraid_vault::time::recurrence::shift_temporal(expected, -15 * 60_000);
        assert_eq!(fires(), [early.as_str(), expected]);
        let undone = last(send(&h, &saved, tap("status/undo")));
        assert!(!status(&undone).refused);
        assert_eq!(task(), before);
        assert_eq!(fires(), original_fires);
    }
}

#[test]
fn replayed_date_delivery_does_not_displace_an_immediately_available_undo() {
    use centraid_domain::apps::reminders::BY_ID;
    let dir = tempfile::tempdir().expect("dir");
    let h = phone(dir.path(), "replayed-due");
    let id = add(&h, json!({"title":"Read","due":"2027-01-03T09:45"}));
    let detail = open(&h, &format!("reminders/task/{id}"));
    let task = || read(&h, &BY_ID, &Args::new().text("id", &id)).remove(0);
    let before = task();
    let saved = choose_due(&h, &detail, 1, "2027-01-04");
    assert_eq!(status(&saved).action_selector_id, "status/undo");
    let duplicate = crate::room_support::change_moment(
        &h,
        saved.instance,
        &task_fact(&detail, "Due").open_selector_id,
        "2027-01-04",
    );
    let drawn = duplicate.shown.last().unwrap_or(&saved);
    assert_eq!(task().due.as_deref(), Some("2027-01-04T09:45"));
    assert_eq!(status(drawn).action_selector_id, "status/undo");
    let undone = last(send(&h, drawn, tap("status/undo")));
    assert_eq!(task(), before);
    let stale = last(crate::room_support::change_moment(
        &h,
        undone.instance,
        &task_fact(&detail, "Due").open_selector_id,
        "2027-01-04",
    ));
    assert!(status(&stale).refused);
    assert_eq!(task(), before);
}

#[test]
fn the_due_fact_and_picker_use_the_same_day_when_travelling() {
    let dir = tempfile::tempdir().expect("dir");
    let h = phone(dir.path(), "cross-day");
    let id = add(
        &h,
        json!({"title":"Call", "due":"2027-01-03T04:30:12.125Z", "zone":"America/New_York"}),
    );
    let detail = last(crate::room_support::room_call(
        &h,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: format!("reminders/task/{id}"),
            tab: "home".to_owned(),
            root: true,
            time_zone: "Asia/Kolkata".to_owned(),
            ..Default::default()
        }),
    ));
    let fact = task_fact(&detail, "Due");
    let moment = fact.moment.as_ref().expect("day picker");
    assert_eq!(moment.value, "2027-01-02T23:30");
    assert_eq!(fact.value, "2 Jan 2027 · 23:30 · New York");
    assert_eq!(moment.display, fact.value);
    let saved = choose_due(&h, &detail, 1, "2027-01-03");
    assert_eq!(
        task_fact(&saved, "Due").value,
        "3 Jan 2027 · 23:30 · New York"
    );
    let undone = last(send(&h, &saved, tap("status/undo")));
    assert_eq!(task_fact(&undone, "Due").value, fact.value);
}

#[test]
fn a_cross_zone_due_later_today_is_not_labeled_yesterday() {
    let dir = tempfile::tempdir().expect("dir");
    let h = phone(dir.path(), "near-zone");
    let id = add(
        &h,
        json!({"title":"Call", "due":"2026-11-27T04:30:12.125Z", "zone":"America/New_York"}),
    );
    let detail = last(crate::room_support::room_call(
        &h,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: format!("reminders/task/{id}"),
            tab: "home".to_owned(),
            root: true,
            time_zone: "Pacific/Kiritimati".to_owned(),
            ..Default::default()
        }),
    ));
    let fact = task_fact(&detail, "Due");
    assert_eq!(fact.value, "26 Nov 2026 · 23:30 · New York");
    assert_ne!(fact.tone, wire::RoomTone::Alert as i32);
}

#[test]
fn changing_a_timed_reminder_to_a_past_day_asks_before_writing() {
    use centraid_domain::apps::reminders::BY_ID;
    let dir = tempfile::tempdir().expect("dir");
    let h = phone(dir.path(), "ask-on-inline");
    let id = add(&h, json!({"title":"Pick up keys","due":"2026-11-28T09:15"}));
    let current = || read(&h, &BY_ID, &Args::new().text("id", &id)).remove(0).due;
    let shown = open(&h, &format!("reminders/task/{id}"));
    let question = choose_due(&h, &shown, 1, "2026-11-25");
    assert!(rendered(&question).contains("25 November 2026"));
    assert_eq!(current().as_deref(), Some("2026-11-28T09:15"));
    let kept = last(send(&h, &question, tap("confirm/yes")));
    let question = choose_due(&h, &kept, 2, "2026-11-25");
    send(&h, &question, tap("confirm/no"));
    assert_eq!(current().as_deref(), Some("2026-11-25T09:15"));
}

#[test]
fn a_morning_alert_in_the_past_needs_consent_even_if_its_due_date_is_tomorrow() {
    use wire::room_change::Value::Option as Pick;
    let dir = tempfile::tempdir().expect("dir");
    let h = phone(dir.path(), "ask-on-form");
    let id = add(&h, json!({"title":"Meet at school","due":"2026-11-27"}));
    let item = open(&h, &format!("reminders/task/{id}"));
    let editor = push(&h, &format!("reminders/task/{id}/edit"));
    let editor = edit_choice(&h, &editor, "field/alert/choice", 1, Pick("1440".into()));
    let question = last(send(&h, &editor, tap("form/save")));
    let text = rendered(&question);
    assert!(
        text.contains("26 November 2026") && text.contains("09:00"),
        "{text}"
    );
    assert!(alert_minutes(&h, &id).is_empty());
    let saved = last(send(&h, &question, tap("confirm/no")));
    assert_eq!(item.instance, saved.instance);
    assert_eq!(alert_minutes(&h, &id), [1440]);
}

#[test]
fn the_form_list_picker_returns_the_created_list_without_saving_the_task() {
    use wire::room_change::Value::Option as Pick;
    let dir = tempfile::tempdir().expect("dir");
    let h = phone(dir.path(), "pick-list-form");
    let root = open(&h, "reminders");
    let editor = push(&h, "reminders/new");
    let editor = last(send(
        &h,
        &editor,
        text_change("field/title", 1, "Buy apples"),
    ));
    assert!(rendered(&editor).contains("New list"));
    let list = edit_choice(
        &h,
        &editor,
        "field/parent_id/choice",
        2,
        Pick("reminders/lists/pick-new".into()),
    );
    let list = last(send(&h, &list, text_change("field/title", 1, "Meals")));
    let back = last(send(&h, &list, tap("form/save")));
    assert_eq!(editor.instance, back.instance);
    assert!(rendered(&back).contains("Buy apples"));
    let list = read(&h, &LISTS_OPEN, &Args::new())
        .into_iter()
        .find(|row| row.list.title == "Meals")
        .expect("the list")
        .list;
    let tasks = || read(&h, &IN_LIST, &Args::new().text("list_id", &list.id));
    assert!(tasks().is_empty());
    let saved = last(send(&h, &back, tap("form/save")));
    assert_eq!(saved.instance, root.instance);
    assert_eq!(tasks()[0].title, "Buy apples");
}

#[test]
fn the_first_timed_due_shows_the_default_lead_and_going_back_to_a_day_stays_silent() {
    use wire::room_change::Value::{Flag, Moment};
    for keep_time in [false, true] {
        let dir = tempfile::tempdir().expect("dir");
        let h = phone(dir.path(), "default-alert");
        let id = add(&h, json!({"title":"Concert"}));
        open(&h, &format!("reminders/task/{id}"));
        let form = push(&h, &format!("reminders/task/{id}/edit"));
        let day = edit_choice(&h, &form, "field/due", 1, Moment("2026-12-05".into()));
        let timed = edit_choice(&h, &day, "field/all_day", 2, Flag(false));
        let page = rendered(&timed);
        assert!(
            page.contains("At due time") && page.contains("Second alert"),
            "{page}"
        );
        let form = if keep_time {
            timed
        } else {
            let silent = edit_choice(&h, &timed, "field/all_day", 3, Flag(true));
            assert!(!rendered(&silent).contains("Second alert"));
            silent
        };
        send(&h, &form, tap("form/save"));
        assert_eq!(
            alert_minutes(&h, &id),
            if keep_time { vec![0] } else { vec![] }
        );
    }
}

#[test]
fn lists_and_calendars_save_and_undo_the_name_and_style_in_one_step() {
    use centraid_domain::apps::{calendar::CALENDAR_BY_ID, reminders::LIST_BY_ID};
    use wire::room_change::Value::Option as Pick;
    for (root, kind) in [("reminders", "task_list"), ("calendar", "calendar")] {
        let dir = tempfile::tempdir().expect("dir");
        let h = phone(dir.path(), "container-save");
        let id = command(
            &h,
            "container.add",
            json!({"kind":kind,"title":"Family","color":"petrol","icon":"Home"}),
            "container",
        )["id"]
            .as_str()
            .expect("an id")
            .to_owned();
        let values = || {
            let args = Args::new().text("id", &id);
            if kind == "task_list" {
                let row = read(&h, &LIST_BY_ID, &args).remove(0);
                (row.title, row.color, row.icon)
            } else {
                let row = read(&h, &CALENDAR_BY_ID, &args).remove(0);
                (row.title, row.color, row.icon)
            }
        };
        let editor = if kind == "task_list" {
            format!("reminders/list/{id}/style")
        } else {
            format!("calendar/calendar/{id}/edit")
        };
        let before = values();
        open(&h, root);
        let form = push(&h, &editor);
        let form = last(send(&h, &form, text_change("field/title", 1, "Trips")));
        let form = edit_choice(&h, &form, "field/color/choice", 2, Pick("blue".into()));
        let form = edit_choice(&h, &form, "field/glyph/choice", 3, Pick("Star".into()));
        let saved = last(send(&h, &form, tap("form/save")));
        assert_eq!(status(&saved).action_selector_id, "status/undo");
        assert_eq!(
            values(),
            ("Trips".into(), Some("blue".into()), Some("Star".into()))
        );
        let undone = last(send(&h, &saved, tap("status/undo")));
        assert!(!status(&undone).refused);
        assert_eq!(values(), before);
        let form = push(&h, &editor);
        let form = last(send(&h, &form, text_change("field/title", 1, "Stale")));
        command(
            &h,
            "container.edit",
            json!({"id":id,"color":"indigo"}),
            "concurrent",
        );
        let refused = last(send(&h, &form, tap("form/save")));
        assert!(status(&refused).refused);
        assert_eq!(
            values(),
            ("Family".into(), Some("indigo".into()), Some("Home".into()))
        );
    }
}
