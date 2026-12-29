use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use centraid_domain::apps::reminder_filters::{
    COUNTS, Due, FILTERS, SLOTS, Sort, Wanted, count_args, in_order, list_args,
};
use centraid_domain::apps::reminders::TaskSummary;
use centraid_domain::read::Args;
use centraid_vault::time::FireZone;
use serde_json::{Value, json};

use crate::room_support::{
    change_flag, change_option, change_text, command, first, open, phone, reader, restarted,
    status_of, tap, text,
};

fn made(handle: &Handle, name: &str, input: Value) -> String {
    let key = format!("{name}/{}", input["title"].as_str().expect("a title"));
    let output = command(handle, name, input, &key);
    output["id"].as_str().expect("an id").to_owned()
}

fn list(handle: &Handle, title: &str) -> String {
    made(
        handle,
        "container.create",
        json!({ "kind": "task_list", "title": title }),
    )
}

fn task(handle: &Handle, input: Value) -> String {
    made(handle, "task.add", input)
}

fn tagged(handle: &Handle, id: &str, label: &str) -> String {
    let input = json!({ "id": id, "label": label });
    let tag = command(handle, "tag.add", input, &format!("{id}/{label}"));
    tag["tag"].as_str().expect("a tag").to_owned()
}

fn page(shown: &wire::RoomResponse) -> String {
    text(shown.shown.last().expect("a room"))
}

fn found(handle: &Handle, wanted: &Wanted, sort: Sort) -> Vec<TaskSummary> {
    let zone = FireZone::named("UTC").expect("a zone");
    let args = list_args(&zone, "2026-11-26", wanted).expect("a day");
    reader(handle)
        .all(in_order(sort), &args)
        .expect("the matches")
}

fn titles(rows: &[TaskSummary]) -> Vec<&str> {
    rows.iter().map(|row| row.title.as_str()).collect()
}

/// Reminders that differ in one condition each, on Thursday 26 November 2026.
fn stocked(handle: &Handle) -> (String, String, String) {
    let (home, work) = (list(handle, "Home"), list(handle, "Work"));
    let sweep = task(
        handle,
        json!({ "title": "Sweep", "parent_id": home, "due": "2026-11-26", "priority": 9 }),
    );
    task(
        handle,
        json!({ "title": "Beds", "parent_id": sweep, "due": "2026-11-27" }),
    );
    task(
        handle,
        json!({ "title": "Late", "parent_id": home, "due": "2026-11-20" }),
    );
    task(
        handle,
        json!({ "title": "Paint", "parent_id": home, "due": "2026-12-20" }),
    );
    let call = task(
        handle,
        json!({ "title": "Call", "parent_id": work, "due": "2026-12-03T23:30", "priority": 1 }),
    );
    let phone = tagged(handle, &call, "phone");
    task(
        handle,
        json!({ "title": "Buy milk", "location_name": "Corner Market" }),
    );
    let done = task(
        handle,
        json!({ "title": "Done", "parent_id": home, "due": "2026-11-26" }),
    );
    command(handle, "task.complete", json!({ "id": done }), "done");
    let star = json!({ "flag": "starred", "ids": [call] });
    command(handle, "flag.set", star, "star");
    (home, work, phone)
}

#[test]
fn every_condition_narrows_the_list_and_the_count_the_same_way() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "filter-conditions");
    let (home, work, phone) = stocked(&handle);
    let any = Wanted::default;
    let due = |due: Due| Wanted { due, ..any() };
    let asked = [
        (
            any(),
            vec!["Late", "Sweep", "Beds", "Call", "Paint", "Buy milk"],
        ),
        (due(Due::Overdue), vec!["Late"]),
        (due(Due::Today), vec!["Sweep"]),
        (due(Due::Week), vec!["Sweep", "Beds", "Call"]),
        (due(Due::Month), vec!["Sweep", "Beds", "Call", "Paint"]),
        (due(Due::None), vec!["Buy milk"]),
        (
            Wanted {
                lists: vec![home.clone()],
                ..any()
            },
            vec!["Late", "Sweep", "Beds", "Paint"],
        ),
        (
            Wanted {
                inbox: true,
                lists: vec![work],
                ..any()
            },
            vec!["Call", "Buy milk"],
        ),
        (
            Wanted {
                tags: vec![phone],
                starred: true,
                ..any()
            },
            vec!["Call"],
        ),
        (
            Wanted {
                placed: true,
                ..any()
            },
            vec!["Buy milk"],
        ),
        (
            Wanted {
                lists: vec![home],
                starred: true,
                ..any()
            },
            vec![],
        ),
    ];
    for (wanted, said) in &asked {
        assert_eq!(
            titles(&found(&handle, wanted, Sort::Date)),
            *said,
            "{wanted:?}"
        );
    }
    let zone = FireZone::named("UTC").expect("a zone");
    for batch in asked.chunks(SLOTS) {
        let wanted: Vec<&Wanted> = batch.iter().map(|(wanted, _)| wanted).collect();
        let args = count_args(&zone, "2026-11-26", &wanted).expect("a day");
        let counts = reader(&handle).run(&COUNTS, &args).expect("one pass").rows[0];
        for ((wanted, said), count) in batch.iter().zip(counts) {
            assert_eq!(count, said.len() as i64, "{wanted:?}");
        }
    }
    assert_eq!(
        titles(&found(&handle, &any(), Sort::Priority))[..2],
        ["Call", "Sweep"]
    );
    assert_eq!(
        titles(&found(&handle, &any(), Sort::Name)),
        ["Beds", "Buy milk", "Call", "Late", "Paint", "Sweep"]
    );
}

#[test]
fn filters_stand_between_the_tiles_and_the_lists_once_there_is_one() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "filter-root");
    let (home, ..) = stocked(&handle);
    let root = open(&handle, "reminders", true);
    let drawn = text(&root);
    assert!(!drawn.contains("#section/filters"), "{drawn}");
    let add = drawn.find("#filters/add").expect("a way to make the first");
    assert!(drawn.find("#lists/add").is_some_and(|lists| lists < add));

    let week = made(
        &handle,
        "task_filter.create",
        json!({ "title": "This week at home", "lists": [home], "due": "week" }),
    );
    made(
        &handle,
        "task_filter.create",
        json!({ "title": "Starred and late", "starred": true, "due": "overdue" }),
    );
    let drawn = text(&open(&handle, "reminders", true));
    let at = |mark: &str| {
        drawn
            .find(mark)
            .unwrap_or_else(|| panic!("{mark}: {drawn}"))
    };
    assert!(at("#section/filters") < at("#section/my-lists"));
    assert!(at("#filters/add") < at("#section/my-lists"));
    assert_eq!(drawn.matches("#filters/add").count(), 1);
    let row = drawn
        .lines()
        .find(|line| line.contains(&format!("#filter/{week} ")))
        .expect("its row");
    assert!(row.contains("meta=\"Home · due in 7 days\""), "{row}");
    assert!(row.contains("trailing=\"2\""), "{row}");
    assert!(drawn.contains("\"Starred · overdue\""), "{drawn}");
}

#[test]
fn the_form_makes_a_filter_and_says_what_matches_while_it_is_being_made() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "filter-form");
    let (home, ..) = stocked(&handle);
    let form = open(&handle, "reminders/filters/new", false);
    assert!(text(&form).contains("6 match now"), "{}", text(&form));
    change_text(&handle, form.instance, "field/title", "This week at home");
    let picking = page(&tap(&handle, form.instance, "field/lists"));
    assert!(picking.contains("Any list"), "{picking}");
    change_option(&handle, form.instance, "field/pick-lists/choice", &home);
    let back = page(&tap(&handle, form.instance, "form/save"));
    assert!(back.contains("4 match now"), "{back}");
    let week = page(&change_option(
        &handle,
        form.instance,
        "field/due/choice",
        "week",
    ));
    assert!(week.contains("2 match now"), "{week}");
    assert!(week.contains("Sweep") && week.contains("Beds"), "{week}");
    let starred = page(&change_flag(&handle, form.instance, "field/starred", true));
    assert!(starred.contains("None match now"), "{starred}");
    change_flag(&handle, form.instance, "field/starred", false);

    drop(handle);
    let handle = restarted(dir.path(), "filter-form-again");
    let kept = open(&handle, "reminders/filters/new", false);
    let drawn = text(&kept);
    for said in ["This week at home", "\"Home\"", "2 match now"] {
        assert!(drawn.contains(said), "{said}: {drawn}");
    }
    tap(&handle, kept.instance, "form/save");
    let rows = reader(&handle).run(&FILTERS, &Args::new()).expect("a read");
    let [filter] = &rows.rows[..] else {
        panic!("one filter: {:?}", rows.rows);
    };
    assert_eq!((filter.due, filter.lists), (Due::Week, 1));
    let blank = text(&open(&handle, "reminders/filters/new", false));
    assert!(!blank.contains("This week at home"), "the draft is spent");
}

#[test]
fn a_filters_page_lists_what_matches_and_a_reminder_added_there_fits_it() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "filter-page");
    let (home, ..) = stocked(&handle);
    let any = task(&handle, json!({ "title": "Dust", "parent_id": home }));
    let quiet = tagged(&handle, &any, "chores");
    let filter = made(
        &handle,
        "task_filter.create",
        json!({
            "title": "Today’s chores", "lists": [home], "due": "today",
            "starred": true, "tags": [quiet],
        }),
    );
    let shown = open(&handle, &format!("reminders/filter/{filter}"), false);
    assert!(
        text(&shown).contains("No open reminders match this filter."),
        "{}",
        text(&shown)
    );
    tap(&handle, shown.instance, "key/add");
    change_text(&handle, shown.instance, "field/quick", "Mop the hall");
    let after = tap(&handle, shown.instance, "capture/return");
    assert!(page(&after).contains("Mop the hall"), "{}", page(&after));
    let wanted = Wanted {
        lists: vec![home],
        due: Due::Today,
        tags: vec![quiet],
        starred: true,
        ..Wanted::default()
    };
    assert_eq!(
        titles(&found(&handle, &wanted, Sort::Date)),
        ["Mop the hall"]
    );
}

#[test]
fn a_list_that_goes_drops_its_condition_until_it_is_back_and_an_edit_keeps_it_waiting() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "filter-lost");
    let (home, ..) = stocked(&handle);
    let filter = made(
        &handle,
        "task_filter.create",
        json!({ "title": "Ours", "lists": [home], "due": "month" }),
    );
    let route = format!("reminders/filter/{filter}");
    let drawn = || text(&open(&handle, &route, false));
    assert!(!drawn().contains("is gone"));
    command(
        &handle,
        "entity.trash",
        json!({ "ids": [home] }),
        "trash the list",
    );
    assert!(
        drawn().contains("A list this filter used is gone. It now looks in every list."),
        "{}",
        drawn()
    );
    assert!(drawn().contains("Call"), "{}", drawn());

    let rename = || {
        let form = open(&handle, &format!("{route}/edit"), false);
        change_text(&handle, form.instance, "field/title", "Ours this month");
        first(tap(&handle, form.instance, "form/save"))
    };
    let saved = rename();
    tap(&handle, saved.instance, "status/undo");
    assert!(drawn().contains("title=\"Ours\""), "{}", drawn());
    rename();
    command(
        &handle,
        "entity.restore",
        json!({ "ids": [home] }),
        "restore the list",
    );
    let back = drawn();
    assert!(back.contains("Ours this month"), "{back}");
    assert!(
        !back.contains("is gone") && !back.contains("Call"),
        "{back}"
    );
}

#[test]
fn a_filter_goes_to_reminders_trash_and_comes_back_and_its_name_is_its_own() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "filter-trash");
    let filter = made(&handle, "task_filter.create", json!({ "title": "Late" }));
    let form = open(&handle, "reminders/filters/new", false);
    let taken = page(&change_text(&handle, form.instance, "field/title", "late"));
    assert!(taken.contains("“Late” already exists."), "{taken}");

    let shown = open(&handle, &format!("reminders/filter/{filter}"), false);
    let after = first(tap(&handle, shown.instance, "filter/menu/trash"));
    let status = status_of(&after).expect("it says what it did");
    assert!(status.sentence.contains("Late"), "{status:?}");
    tap(&handle, after.instance, "status/undo");
    let live = reader(&handle).run(&FILTERS, &Args::new()).expect("a read");
    assert_eq!(live.rows.len(), 1);
    command(
        &handle,
        "entity.trash",
        json!({ "ids": [filter] }),
        "trash it again",
    );
    let trash = text(&open(&handle, "reminders/trash", false));
    assert!(
        trash.contains("Late") && trash.contains("Filter"),
        "{trash}"
    );
}
