use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_core::{Core, CoreConfig, Handle};
use centraid_screens::room::snapshot;
use centraid_vault::clock::{FixedClock, SeededIds};
use serde_json::json;

const WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon art";
const NOW: i64 = 1_781_517_600_000; // 2026-06-15T10:00:00Z

const ERRANDS: &str = "01900000-0000-7000-8000-000000000a01";
const PRODUCE: &str = "01900000-0000-7000-8000-000000000a02";
const DAIRY: &str = "01900000-0000-7000-8000-000000000a03";
const BANANAS: &str = "01900000-0000-7000-8000-000000000a04";
const OAT_MILK: &str = "01900000-0000-7000-8000-000000000a05";
const COFFEE: &str = "01900000-0000-7000-8000-000000000a06";
const DECAF: &str = "01900000-0000-7000-8000-000000000a07";
const RECEIPT: &str = "01900000-0000-7000-8000-000000000a08";
const ZUCCHINI: &str = "01900000-0000-7000-8000-000000000a09";

const WORK: &str = "01900000-0000-7000-8000-000000000b01";
const INVOICE: &str = "01900000-0000-7000-8000-000000000b02";
const PASSPORT: &str = "01900000-0000-7000-8000-000000000b03";
const STANDUP: &str = "01900000-0000-7000-8000-000000000b04";
const PRIYA: &str = "01900000-0000-7000-8000-000000000b05";

fn phone(dir: &std::path::Path) -> Handle {
    let seed = centraid_identity::RecoveryPhrase::parse(WORDS)
        .expect("the vector parses")
        .seed();
    let handle = Core::open(
        CoreConfig::new(dir.join("vault.db"))
            .with_seed(seed, 0)
            .with_clock(
                Arc::new(FixedClock::at(NOW)),
                Arc::new(SeededIds::new("reminders-lists")),
            ),
    )
    .expect("the core opens");
    handle
        .with_vault(|vault| Ok(vault.found("Household", "Ada")?))
        .expect("it founds");
    centraid_screens::attach(&handle);
    handle
}

fn room_call(handle: &Handle, kind: wire::room_request::Kind) -> Vec<wire::RoomShown> {
    let answer = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(kind),
            })),
        })
        .expect("room call answers")
        .kind
        .expect("an answer");
    match answer {
        wire::response::Kind::Room(resp) => resp.shown,
        other => panic!("not a room response: {other:?}"),
    }
}

fn open(handle: &Handle, key: &str) -> wire::RoomShown {
    room_call(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: key.to_owned(),
            tab: "reminders".to_owned(),
            root: key == "reminders",
            ..Default::default()
        }),
    )
    .remove(0)
}

fn send(handle: &Handle, instance: u64, kind: wire::room_event::Kind) -> wire::RoomShown {
    room_call(
        handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance,
            event: Some(wire::RoomEvent { kind: Some(kind) }),
        }),
    )
    .remove(0)
}

fn tap(id: &str) -> wire::room_event::Kind {
    wire::room_event::Kind::Tap(wire::RoomTap {
        selector_id: id.to_owned(),
    })
}

fn text_change(id: &str, seq: u64, value: &str) -> wire::room_event::Kind {
    wire::room_event::Kind::Change(wire::RoomChange {
        selector_id: id.to_owned(),
        seq,
        value: Some(wire::room_change::Value::Text(value.to_owned())),
    })
}

fn cmd(handle: &Handle, name: &str, input: serde_json::Value, key: &str) {
    let outcome = handle.command(name, &input, key).expect("command runs");
    assert_eq!(
        outcome.status,
        centraid_vault::CommandStatus::Executed,
        "{name}: {:?}",
        outcome.reason
    );
}

fn text(shown: &wire::RoomShown) -> String {
    snapshot::render(shown.room.as_ref().expect("a room"))
}

fn at(haystack: &str, needle: &str) -> usize {
    haystack
        .find(needle)
        .unwrap_or_else(|| panic!("{needle:?} not in:\n{haystack}"))
}

fn quick_field(shown: &wire::RoomShown) -> (String, u64) {
    let Some(wire::room::State::Ready(ready)) =
        shown.room.as_ref().and_then(|room| room.state.clone())
    else {
        panic!("a ready room");
    };
    for block in ready.blocks {
        if let Some(wire::room_block::Kind::Form(form)) = block.kind {
            for field in form.fields {
                if field.selector_id == "field/quick"
                    && let Some(wire::room_field::Input::Text(text)) = field.input
                {
                    return (text.value, text.rev);
                }
            }
        }
    }
    panic!("no quick add field");
}

fn seed_errands(handle: &Handle) {
    cmd(
        handle,
        "container.create",
        json!({ "id": ERRANDS, "kind": "task_list", "title": "Errands", "color": "mustard" }),
        "errands",
    );
    cmd(
        handle,
        "task_list.section_add",
        json!({ "id": ERRANDS, "section_id": PRODUCE, "title": "Produce" }),
        "produce",
    );
    cmd(
        handle,
        "task_list.section_add",
        json!({ "id": ERRANDS, "section_id": DAIRY, "title": "Dairy" }),
        "dairy",
    );
    for (id, title, section, due) in [
        (ZUCCHINI, "Zucchini", Some(PRODUCE), Some("2026-06-20")),
        (BANANAS, "Bananas", Some(PRODUCE), Some("2026-06-16")),
        (OAT_MILK, "Oat milk", Some(DAIRY), None),
        (COFFEE, "Coffee beans", None, None),
        (RECEIPT, "Old receipt", None, None),
    ] {
        let mut input = json!({ "id": id, "title": title, "parent_id": ERRANDS });
        if let Some(section) = section {
            input["section_id"] = json!(section);
        }
        if let Some(due) = due {
            input["due"] = json!(due);
        }
        cmd(handle, "task.add", input, id);
    }
    cmd(
        handle,
        "task.add",
        json!({ "id": DECAF, "title": "Decaf for Ana", "parent_id": COFFEE }),
        "decaf",
    );
    cmd(handle, "task.complete", json!({ "id": RECEIPT }), "done");
}

#[test]
fn a_list_draws_its_sections_subtasks_and_completed_foot() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    seed_errands(&handle);

    let list = open(&handle, &format!("reminders/list/{ERRANDS}"));
    let page = text(&list);
    let produce = at(&page, &format!("#section/s/{PRODUCE}"));
    let dairy = at(&page, &format!("#section/s/{DAIRY}"));
    assert!(
        at(&page, "\"Coffee beans\"") < produce,
        "unsectioned first:\n{page}"
    );
    assert!(produce < at(&page, "\"Bananas\"") && at(&page, "\"Bananas\"") < dairy);
    assert!(dairy < at(&page, "\"Oat milk\""));
    assert!(page.contains("meta=\"1 subtask\""), "{page}");
    assert!(at(&page, "\"Coffee beans\"") < at(&page, "\"Decaf for Ana\""));
    assert!(
        !page.contains("\"Old receipt\""),
        "completed rows stay apart:\n{page}"
    );
    assert!(page.contains("\"1 completed\""), "{page}");
    assert!(page.contains("#completed/toggle"), "{page}");
    assert!(page.contains("#completed/clear"), "{page}");
    assert!(page.contains("filter"), "the funnel:\n{page}");
    assert!(page.contains("#reminders-filter-sort-title"), "{page}");
    assert!(page.contains("#menu/new-section"), "{page}");
    assert!(
        !page.contains("section #section/list-tasks \"Errands\""),
        "one title only:\n{page}"
    );

    let shown = send(&handle, list.instance, tap("completed/toggle"));
    assert!(text(&shown).contains("\"Old receipt\""), "{}", text(&shown));
    let reopened = open(&handle, &format!("reminders/list/{ERRANDS}"));
    assert!(
        text(&reopened).contains("\"Old receipt\""),
        "Show completed is kept per list on the phone"
    );

    let sorted = send(&handle, reopened.instance, tap("reminders-filter-sort-due"));
    let sorted_page = text(&sorted);
    assert!(
        at(&sorted_page, "\"Bananas\"") < at(&sorted_page, "\"Zucchini\""),
        "{sorted_page}"
    );
    let by_title = send(
        &handle,
        reopened.instance,
        tap("reminders-filter-sort-title"),
    );
    let by_title_page = text(&by_title);
    assert!(at(&by_title_page, "\"Bananas\"") < at(&by_title_page, "\"Zucchini\""));
    let again = open(&handle, &format!("reminders/list/{ERRANDS}"));
    assert!(
        text(&again).contains("item \"Title\" checked"),
        "the sort is kept per list:\n{}",
        text(&again)
    );

    let cleared = send(&handle, again.instance, tap("completed/clear"));
    assert!(!text(&cleared).contains("\"Old receipt\""));
    assert!(!text(&cleared).contains("1 completed"));
    let inbox = open(&handle, "reminders/inbox");
    assert!(!text(&inbox).contains("Old receipt"));
}

#[test]
fn quick_add_files_into_the_list_and_a_new_section_lands_under_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    seed_errands(&handle);

    let list = open(&handle, &format!("reminders/list/{ERRANDS}"));
    let closed = text(&list);
    assert!(!closed.contains("#key/done"), "no Done until the row opens");
    assert!(
        !closed.contains("#field/quick"),
        "no row until New reminder"
    );
    let opened = text(&send(&handle, list.instance, tap("list/new")));
    assert!(
        opened.contains("key add sym=\"Check\" \"Done\" #key/done"),
        "the ink Done key:\n{opened}"
    );
    let typed = send(
        &handle,
        list.instance,
        text_change("field/quick", 1, "Eggs"),
    );
    let added = send(&handle, list.instance, tap("capture/return"));
    let status = added
        .room
        .as_ref()
        .and_then(|room| room.status_line.as_ref())
        .expect("a status line");
    assert_eq!(status.sentence, "Reminder added");
    let page = text(&added);
    assert!(page.contains("\"Eggs\""), "{page}");
    let (typed_value, typed_rev) = quick_field(&typed);
    let (value, rev) = quick_field(&added);
    assert_eq!(typed_value, "Eggs");
    assert_eq!(value, "");
    assert!(rev > typed_rev, "the shell adopts the cleared field");
    assert!(
        page.contains("#field/quick"),
        "Return opens the next row:\n{page}"
    );
    let closed = text(&send(&handle, list.instance, tap("capture/return")));
    assert!(
        !closed.contains("#field/quick"),
        "Return on an empty row closes it:\n{closed}"
    );

    let inbox = open(&handle, "reminders/inbox");
    let _ = send(&handle, inbox.instance, tap("key/add"));
    let _ = send(
        &handle,
        inbox.instance,
        text_change("field/quick", 1, "Pick up library books tomorrow"),
    );
    let previewed = text(&send(
        &handle,
        inbox.instance,
        text_change("field/quick", 2, "Pick up library books tomorrow"),
    ));
    assert!(
        previewed.contains("Review before adding · due Tue 16 Jun"),
        "{previewed}"
    );
    let filed = text(&send(&handle, inbox.instance, tap("key/done")));
    assert!(filed.contains("\"Pick up library books\""), "{filed}");
    assert!(filed.contains("Tomorrow"), "{filed}");

    let form = open(&handle, &format!("reminders/list/{ERRANDS}/sections/new"));
    let _ = send(
        &handle,
        form.instance,
        text_change("field/title", 1, "Frozen"),
    );
    let saved = send(&handle, form.instance, tap("form/save"));
    assert!(
        !saved
            .room
            .as_ref()
            .and_then(|room| room.status_line.as_ref())
            .is_some_and(|line| line.refused)
    );
    let list = open(&handle, &format!("reminders/list/{ERRANDS}"));
    let page = text(&list);
    let headings: Vec<&str> = page
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with("section #section/s/"))
        .collect();
    assert!(
        headings
            .last()
            .is_some_and(|line| line.ends_with("\"Frozen\"")),
        "a new section is last: {headings:?}"
    );
}

#[test]
fn today_says_done_marks_priority_meta_and_catches_up() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    cmd(
        &handle,
        "container.create",
        json!({ "id": WORK, "kind": "task_list", "title": "Work" }),
        "work",
    );
    cmd(
        &handle,
        "person.add",
        json!({ "id": PRIYA, "title": "Priya Nair" }),
        "priya",
    );
    cmd(
        &handle,
        "task.add",
        json!({ "id": INVOICE, "title": "Send invoice", "due": "2026-06-15T09:30",
                "parent_id": WORK, "priority": 5, "rule": "FREQ=WEEKLY" }),
        "invoice",
    );
    cmd(
        &handle,
        "edge.add",
        json!({ "from": INVOICE, "rel": "about", "to": PRIYA }),
        "about",
    );
    cmd(
        &handle,
        "tag.add",
        json!({ "id": INVOICE, "label": "billing" }),
        "tag",
    );
    cmd(
        &handle,
        "task.add",
        json!({ "id": PASSPORT, "title": "Renew passport", "due": "2026-06-10",
                "parent_id": WORK }),
        "passport",
    );
    cmd(
        &handle,
        "task.add",
        json!({ "id": STANDUP, "title": "Prep standup", "due": "2026-06-15",
                "parent_id": WORK }),
        "standup",
    );
    cmd(&handle, "task.complete", json!({ "id": STANDUP }), "done");

    let today = open(&handle, "reminders/smart/today");
    let page = text(&today);
    assert!(page.contains("2 to do · 1 done"), "{page}");
    assert!(page.contains("\"!! Send invoice\""), "{page}");
    assert!(
        page.contains("meta=\"Work · 09:30 · Weekly · #billing · @ Priya Nair\""),
        "{page}"
    );
    assert!(page.contains("\"Catch up\""), "{page}");
    assert!(page.contains("#today/new"), "the New reminder bar:\n{page}");
    assert!(
        page.contains("\"Prep standup\""),
        "Today shows what got done:\n{page}"
    );
    assert!(page.contains("filter"), "the funnel:\n{page}");
    assert!(page.contains("#reminders-filter-show-completed"), "{page}");

    let home = open(&handle, "reminders");
    let _ = send(&handle, home.instance, tap("reminders-filter-sort-title"));
    let after_home_sort = text(&open(&handle, "reminders/smart/today"));
    assert!(
        after_home_sort.contains("\"Prep standup\""),
        "the home's sort leaves Today's Show completed alone:\n{after_home_sort}"
    );
    let today = open(&handle, "reminders/smart/today");

    let catch_up = send(&handle, today.instance, tap("overdue/catch-up"));
    let catch_page = text(&catch_up);
    assert!(catch_page.contains("\"Renew passport\""), "{catch_page}");
    assert!(
        catch_page.contains("#catch-up/complete-all"),
        "{catch_page}"
    );
    let _ = send(&handle, catch_up.instance, tap("catch-up/complete-all"));
    let after = text(&open(&handle, "reminders/smart/today"));
    assert!(!after.contains("Overdue"), "{after}");
    assert!(after.contains("1 to do · 2 done"), "{after}");
}

#[test]
fn the_home_has_the_funnel_and_an_add_list_row() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    seed_errands(&handle);
    let home = text(&open(&handle, "reminders"));
    assert!(home.contains("filter"), "{home}");
    assert!(home.contains("#reminders-filter-sort-manual"), "{home}");
    assert!(home.contains("row #lists/add \"Add List\""), "{home}");
    assert!(!home.contains("trailing \"New list\""), "{home}");
}

#[test]
fn a_task_moves_into_a_section_from_its_row_menu() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    seed_errands(&handle);
    let list = open(&handle, &format!("reminders/list/{ERRANDS}"));
    let page = text(&list);
    assert!(
        page.contains(&format!("#list-task/{COFFEE}/menu/section/{DAIRY}")),
        "{page}"
    );
    let moved = text(&send(
        &handle,
        list.instance,
        tap(&format!("list-task/{COFFEE}/menu/section/{DAIRY}")),
    ));
    let dairy = at(&moved, &format!("#section/s/{DAIRY}"));
    assert!(dairy < at(&moved, "\"Coffee beans\""), "{moved}");
    let back = text(&send(
        &handle,
        list.instance,
        tap(&format!("list-task/{COFFEE}/menu/section/none")),
    ));
    assert!(
        at(&back, "\"Coffee beans\"") < at(&back, &format!("#section/s/{PRODUCE}")),
        "{back}"
    );
}
