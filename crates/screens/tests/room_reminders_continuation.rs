use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_core::{Core, CoreConfig, Handle};
use centraid_domain::apps::reminders as reminder_reads;
use centraid_domain::read::{Args, Reader};
use centraid_screens::room::snapshot;
use centraid_vault::clock::{FixedClock, SeededIds};
use serde_json::json;

const WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon art";
const NOW: i64 = 1_781_517_600_000;
const ROWS: usize = 501;

fn phone(dir: &std::path::Path) -> Handle {
    let seed = centraid_identity::RecoveryPhrase::parse(WORDS)
        .expect("recovery phrase parses")
        .seed();
    let handle = Core::open(
        CoreConfig::new(dir.join("vault.db"))
            .with_seed(seed, 0)
            .with_clock(
                Arc::new(FixedClock::at(NOW)),
                Arc::new(SeededIds::new("reminders-continuation")),
            ),
    )
    .expect("Core opens");
    handle
        .with_vault(|vault| Ok(vault.found("Household", "Ada")?))
        .expect("vault is founded");
    centraid_screens::attach(&handle);
    handle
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

fn request(handle: &Handle, kind: wire::room_request::Kind) -> wire::RoomResponse {
    let response = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(kind),
            })),
        })
        .expect("Room request answers")
        .kind
        .expect("response kind exists");
    match response {
        wire::response::Kind::Room(response) => response,
        other => panic!("expected Room response, got {other:?}"),
    }
}

fn open(handle: &Handle, key: &str, root: bool) -> wire::RoomShown {
    request(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: key.to_owned(),
            tab: "reminders".to_owned(),
            root,
            ..Default::default()
        }),
    )
    .shown
    .into_iter()
    .find(|shown| shown.room.as_ref().is_some_and(|room| room.key == key))
    .expect("opened room is shown")
}

fn tap(handle: &Handle, shown: &wire::RoomShown, selector_id: &str) -> wire::RoomShown {
    request(
        handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance: shown.instance,
            event: Some(wire::RoomEvent {
                kind: Some(wire::room_event::Kind::Tap(wire::RoomTap {
                    selector_id: selector_id.to_owned(),
                })),
            }),
        }),
    )
    .shown
    .into_iter()
    .find(|next| {
        next.room
            .as_ref()
            .is_some_and(|room| room.key == shown.room.as_ref().expect("shown room").key)
    })
    .expect("tap returns the same room")
}

fn push(handle: &Handle, shown: &wire::RoomShown, selector_id: &str, key: &str) -> wire::RoomShown {
    request(
        handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance: shown.instance,
            event: Some(wire::RoomEvent {
                kind: Some(wire::room_event::Kind::Tap(wire::RoomTap {
                    selector_id: selector_id.to_owned(),
                })),
            }),
        }),
    )
    .shown
    .into_iter()
    .find(|next| next.room.as_ref().is_some_and(|room| room.key == key))
    .expect("pushed room is shown")
}

fn ready(shown: &wire::RoomShown) -> &[wire::RoomBlock] {
    shown
        .room
        .as_ref()
        .and_then(|room| room.state.as_ref())
        .and_then(|state| match state {
            wire::room::State::Ready(ready) => Some(ready.blocks.as_slice()),
            _ => None,
        })
        .expect("room is ready")
}

fn rows_and_next(
    shown: &wire::RoomShown,
    section_selector: &str,
    row_prefix: &str,
) -> (Vec<String>, String) {
    let section = ready(shown)
        .iter()
        .find_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::Section(section))
                if section.selector_id == section_selector =>
            {
                Some(section)
            }
            _ => None,
        })
        .expect("continuation section exists");
    let rows = section
        .blocks
        .iter()
        .filter_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::Row(row)) if row.selector_id.starts_with(row_prefix) => {
                Some(row.selector_id.clone())
            }
            _ => None,
        })
        .collect();
    (rows, section.next_page_selector_id.clone())
}

fn assert_all_pages(
    handle: &Handle,
    mut shown: wire::RoomShown,
    section: &str,
    row_prefix: &str,
    expected_rows: usize,
) -> wire::RoomShown {
    let mut previous = Vec::new();
    loop {
        let (rows, next) = rows_and_next(&shown, section, row_prefix);
        assert!(
            rows.len() >= previous.len(),
            "continuation never drops rows"
        );
        assert_eq!(
            &rows[..previous.len()],
            previous.as_slice(),
            "continuation retains the earlier ordered rows"
        );
        assert_eq!(
            rows.iter().collect::<std::collections::BTreeSet<_>>().len(),
            rows.len(),
            "continuation does not repeat rows"
        );
        previous = rows;
        if next.is_empty() {
            break;
        }
        shown = tap(handle, &shown, &next);
    }
    assert_eq!(
        previous.len(),
        expected_rows,
        "all source rows are reachable"
    );
    shown
}

fn task_id(index: usize) -> String {
    format!("01910000-0000-7000-8000-{index:012}")
}

#[test]
fn inbox_continues_past_500_tasks_and_matches_its_aggregate_count() {
    let dir = tempfile::tempdir().expect("temporary vault");
    let handle = phone(dir.path());
    for index in 0..ROWS {
        cmd(
            &handle,
            "task.add",
            json!({"id":task_id(index), "title":format!("Inbox task {index:03}")}),
            &format!("inbox-task-{index}"),
        );
    }

    let reader = Reader::open(handle.path()).expect("registered read reader");
    let inbox_count = reader
        .run(&reminder_reads::INBOX_COUNT, &Args::new())
        .expect("inbox count read")
        .rows[0];
    assert_eq!(inbox_count, ROWS as i64);

    let root = open(&handle, "reminders", true);
    let root_text = snapshot::render(root.room.as_ref().expect("root room"));
    assert!(
        root_text.contains(&format!("trailing=\"{ROWS}\"")),
        "{root_text}"
    );
    let inbox = push(&handle, &root, "list/inbox", "reminders/inbox");
    assert_eq!(inbox.room.as_ref().expect("inbox").key, "reminders/inbox");
    let complete = assert_all_pages(&handle, inbox, "section/inbox", "inbox-task/", ROWS);
    assert!(
        rows_and_next(&complete, "section/inbox", "inbox-task/")
            .1
            .is_empty()
    );
}

#[test]
fn task_list_detail_continues_past_500_tasks_without_reordering_or_duplicates() {
    let dir = tempfile::tempdir().expect("temporary vault");
    let handle = phone(dir.path());
    const LIST: &str = "01910000-0000-7000-8000-999999999999";
    cmd(
        &handle,
        "container.create",
        json!({"id":LIST, "kind":"task_list", "title":"Review list"}),
        "task-list",
    );
    for index in 0..ROWS {
        cmd(
            &handle,
            "task.add",
            json!({
                "id": task_id(index),
                "title": format!("List task {index:03}"),
                "parent_id": LIST
            }),
            &format!("list-task-{index}"),
        );
    }

    let list = open(&handle, &format!("reminders/list/{LIST}"), false);
    let complete = assert_all_pages(&handle, list, "section/list-tasks", "list-task/", ROWS);
    assert!(
        rows_and_next(&complete, "section/list-tasks", "list-task/")
            .1
            .is_empty()
    );
}

#[test]
fn reminder_list_chooser_continues_past_500_lists_without_repeating_rows() {
    let dir = tempfile::tempdir().expect("temporary vault");
    let handle = phone(dir.path());
    let initial_root = open(&handle, "reminders", true);
    let (baseline_rows, baseline_next) = rows_and_next(&initial_root, "section/my-lists", "list/");
    assert_eq!(baseline_rows, ["list/inbox"]);
    assert!(baseline_next.is_empty());

    for index in 0..ROWS {
        cmd(
            &handle,
            "container.create",
            json!({
                "id": task_id(index),
                "kind": "task_list",
                "title": format!("Task list {index:03}")
            }),
            &format!("task-list-{index}"),
        );
    }

    let root = open(&handle, "reminders", true);
    let complete = assert_all_pages(
        &handle,
        root,
        "section/my-lists",
        "list/",
        baseline_rows.len() + ROWS,
    );
    let (rows, next) = rows_and_next(&complete, "section/my-lists", "list/");
    assert!(
        rows.contains(&"list/inbox".to_owned()),
        "Inbox remains reachable"
    );
    for index in 0..ROWS {
        assert!(rows.contains(&format!("list/{}", task_id(index))));
    }
    assert!(next.is_empty(), "no More row remains after the last list");
}

#[test]
fn a_list_shows_the_open_tasks_its_main_count_names() {
    let dir = tempfile::tempdir().expect("temporary vault");
    let handle = phone(dir.path());
    const LIST: &str = "01910000-0000-7000-8000-888888888888";
    cmd(
        &handle,
        "container.create",
        json!({"id":LIST, "kind":"task_list", "title":"Errands"}),
        "errands",
    );
    for index in 0..3 {
        cmd(
            &handle,
            "task.add",
            json!({"id": task_id(index), "title": format!("Errand {index}"), "parent_id": LIST}),
            &format!("errand-{index}"),
        );
    }
    cmd(
        &handle,
        "task.complete",
        json!({"id": task_id(0)}),
        "errand-done",
    );

    let root = open(&handle, "reminders", true);
    let root_text = snapshot::render(root.room.as_ref().expect("root room"));
    assert!(
        root_text.contains(&format!("row #list/{LIST} \"Errands\"")),
        "{root_text}"
    );
    assert!(root_text.contains("trailing=\"2\""), "{root_text}");
    let list = open(&handle, &format!("reminders/list/{LIST}"), false);
    let (rows, _) = rows_and_next(&list, "section/list-tasks", "list-task/");
    assert_eq!(
        rows.len(),
        2,
        "the list shows the two open errands Main counts"
    );
}

#[test]
fn move_offers_lists_not_other_records() {
    let dir = tempfile::tempdir().expect("temporary vault");
    let handle = phone(dir.path());
    const LIST: &str = "01910000-0000-7000-8000-777777777777";
    cmd(
        &handle,
        "container.create",
        json!({"id":LIST, "kind":"task_list", "title":"Errands"}),
        "errands",
    );
    for index in 0..2 {
        cmd(
            &handle,
            "task.add",
            json!({"id": task_id(index), "title": format!("Errand {index}")}),
            &format!("errand-{index}"),
        );
    }

    let organizer = open(&handle, &format!("organize/{}", task_id(0)), false);
    let text = snapshot::render(organizer.room.as_ref().expect("organizer"));
    assert!(text.contains(&format!("organize/move/{LIST}")), "{text}");
    assert!(
        !text.contains(&format!("organize/move/{}", task_id(1))),
        "another reminder is not a destination: {text}"
    );
}
