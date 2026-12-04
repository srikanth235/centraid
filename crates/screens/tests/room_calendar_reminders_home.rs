#[path = "support/search.rs"]
mod search_support;
use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_core::{Core, CoreConfig, Handle};
use centraid_domain::apps::{
    calendar as calendar_reads, entity as entity_reads, reminders as reminder_reads,
};
use centraid_domain::read::{Args, Reader};
use centraid_screens::room::snapshot;
use centraid_vault::clock::{FixedClock, SeededIds};
use serde_json::json;

const WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon art";
const NOW: i64 = 1_781_517_600_000; // 2026-06-15T10:00:00Z

const CAL_ID: &str = "01900000-0000-7000-8000-000000000101";
const EV_STANDUP: &str = "01900000-0000-7000-8000-000000000102";
const EV_INVITE: &str = "01900000-0000-7000-8000-000000000103";
const LIST_WORK: &str = "01900000-0000-7000-8000-000000000201";
const TASK_TODAY: &str = "01900000-0000-7000-8000-000000000202";
const TASK_OVERDUE: &str = "01900000-0000-7000-8000-000000000203";
const TASK_SUB: &str = "01900000-0000-7000-8000-000000000204";
const TASK_DONE: &str = "01900000-0000-7000-8000-000000000205";
const TASK_INBOX: &str = "01900000-0000-7000-8000-000000000206";
const PERSON_ID: &str = "01900000-0000-7000-8000-000000000301";

fn phone(dir: &std::path::Path) -> Handle {
    let seed = centraid_identity::RecoveryPhrase::parse(WORDS)
        .expect("the vector parses")
        .seed();
    let handle = Core::open(
        CoreConfig::new(dir.join("vault.db"))
            .with_seed(seed, 0)
            .with_clock(
                Arc::new(FixedClock::at(NOW)),
                Arc::new(SeededIds::new("wave1-rooms")),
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
        wire::response::Kind::Room(resp) => resp
            .shown
            .into_iter()
            .map(|s| search_support::settle(handle, s))
            .collect(),
        other => panic!("not a room response: {other:?}"),
    }
}

fn open(handle: &Handle, key: &str, tab: &str, root: bool) -> wire::RoomShown {
    room_call(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: key.to_owned(),
            tab: tab.to_owned(),
            root,
            ..Default::default()
        }),
    )
    .remove(0)
}

fn send(handle: &Handle, instance: u64, kind: wire::room_event::Kind) -> Vec<wire::RoomShown> {
    send_response(handle, instance, kind).shown
}

fn send_response(
    handle: &Handle,
    instance: u64,
    kind: wire::room_event::Kind,
) -> wire::RoomResponse {
    let answer = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(wire::room_request::Kind::Send(wire::RoomSend {
                    instance,
                    event: Some(wire::RoomEvent { kind: Some(kind) }),
                })),
            })),
        })
        .expect("room send answers")
        .kind
        .expect("an answer");
    match answer {
        wire::response::Kind::Room(mut response) => {
            response.shown = response
                .shown
                .into_iter()
                .map(|s| search_support::settle(handle, s))
                .collect();
            response
        }
        other => panic!("not a room response: {other:?}"),
    }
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

fn seed_world(handle: &Handle) {
    cmd(
        handle,
        "container.create",
        json!({ "id": CAL_ID, "kind": "calendar", "title": "Family", "color": "petrol" }),
        "seed-cal",
    );
    cmd(
        handle,
        "person.add",
        json!({ "id": PERSON_ID, "title": "Priya Nair" }),
        "seed-person",
    );
    cmd(
        handle,
        "person.add_date",
        json!({ "id": PERSON_ID, "kind": "birthday", "date": "1990-06-15" }),
        "seed-bday",
    );
    cmd(
        handle,
        "event.propose",
        json!({
            "id": EV_STANDUP,
            "title": "Morning standup",
            "starts": "2026-06-15T09:00",
            "ends": "2026-06-15T09:30",
            "timing": "floating",
            "calendar_id": CAL_ID,
            "location": "Kitchen",
            "rule": "FREQ=WEEKLY",
            "reminders": [15],
            "guests": [{ "person_id": PERSON_ID, "status": "accepted" }]
        }),
        "seed-ev1",
    );
    cmd(
        handle,
        "event.propose",
        json!({
            "id": EV_INVITE,
            "title": "Design review",
            "starts": "2026-06-15T14:00",
            "ends": "2026-06-15T15:00",
            "timing": "floating",
            "calendar_id": CAL_ID,
            "status": "tentative",
            "guests": [{ "address": "alex@example.com", "name": "Alex", "status": "accepted", "organizer": true }],
            "arrived_via": "ics",
            "arrived_label": "invite.ics"
        }),
        "seed-ev2",
    );
    cmd(
        handle,
        "container.create",
        json!({ "id": LIST_WORK, "kind": "task_list", "title": "Work" }),
        "seed-list",
    );
    cmd(
        handle,
        "task.add",
        json!({
            "id": TASK_TODAY,
            "title": "Send invoice",
            "due": "2026-06-15",
            "parent_id": LIST_WORK,
            "priority": 1
        }),
        "seed-task1",
    );
    cmd(
        handle,
        "task.add",
        json!({
            "id": TASK_OVERDUE,
            "title": "Renew passport",
            "due": "2026-06-10",
            "parent_id": LIST_WORK
        }),
        "seed-task2",
    );
    cmd(
        handle,
        "task.add",
        json!({
            "id": TASK_SUB,
            "title": "Attach receipt",
            "parent_id": TASK_TODAY
        }),
        "seed-sub",
    );
    cmd(
        handle,
        "task.add",
        json!({
            "id": TASK_DONE,
            "title": "Book flights",
            "due": "2026-06-14",
            "done_at": "2026-06-14T18:00:00.000Z"
        }),
        "seed-done",
    );
    cmd(
        handle,
        "task.add",
        json!({ "id": TASK_INBOX, "title": "Pay water bill" }),
        "seed-inbox-task",
    );
    cmd(
        handle,
        "flag.set",
        json!({ "flag": "starred", "ids": [TASK_TODAY] }),
        "seed-star",
    );
}

fn room_of(shown: &wire::RoomShown) -> &wire::Room {
    shown.room.as_ref().expect("a room")
}

#[test]
fn calendar_day_grid_tentative_invite_detail_ics_and_trash() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    seed_world(&handle);

    let root = open(&handle, "calendar", "calendar", true);
    snapshot::assert_room("calendar_day", room_of(&root));
    let grid = room_of(&root)
        .state
        .as_ref()
        .and_then(|state| match state {
            wire::room::State::Ready(ready) => Some(&ready.blocks),
            _ => None,
        })
        .and_then(|blocks| {
            blocks.iter().find_map(|block| match block.kind.as_ref() {
                Some(wire::room_block::Kind::CalendarGrid(grid)) => Some(grid),
                _ => None,
            })
        })
        .expect("the calendar has a ready day grid");
    let day = grid
        .days
        .iter()
        .find(|day| day.day == "2026-06-15")
        .expect("today is in the visible grid");
    assert_eq!(
        grid.overdue_label, "Overdue",
        "the heading is a word; the canvas draws the count beside it"
    );
    assert_eq!(grid.overdue.len(), 1);
    assert!(day.a11y_label.contains("Morning standup"), "{day:?}");
    assert!(day.a11y_label.contains("Design review"), "{day:?}");
    assert!(day.a11y_label.contains("Send invoice"), "{day:?}");
    assert!(day.a11y_label.contains("Priya Nair"), "{day:?}");
    let review = day
        .items
        .iter()
        .find(|item| item.title == "Design review")
        .expect("the tentative invite is on the day");
    assert!(review.tentative, "a tentative event is drawn dashed amber");
    assert!(review.a11y_label.ends_with("Tentative"), "{review:?}");
    let standup = day
        .items
        .iter()
        .find(|item| item.title == "Morning standup")
        .expect("the confirmed standup is on the day");
    assert!(!standup.tentative, "{standup:?}");

    // Switch lens to week and verify D3 persistence.
    let week = send(&handle, root.instance, tap("key/view/menu/week")).remove(0);
    let rendered = snapshot::render(room_of(&week));
    assert!(rendered.contains("calendar_grid week"), "{rendered}");

    // An invite says who sent it, read-only: no RSVP, no "Needs reply" (owner, 2026-12-01).
    assert!(!rendered.contains("needs-reply"), "{rendered}");
    assert!(!rendered.contains("Needs reply"), "{rendered}");
    let invite = open(
        &handle,
        &format!("calendar/event/{EV_INVITE}"),
        "calendar",
        false,
    );
    let invite_text = snapshot::render(room_of(&invite));
    assert!(invite_text.contains("Design review"), "{invite_text}");
    assert!(!invite_text.contains("Needs reply"), "{invite_text}");
    assert!(!invite_text.contains("guest/accept"), "{invite_text}");
    assert!(
        invite_text.contains("fact \"Invited by\" \"Alex\""),
        "{invite_text}"
    );

    // Open event detail.
    let detail = open(
        &handle,
        &format!("calendar/event/{EV_STANDUP}"),
        "calendar",
        false,
    );
    let detail_text = snapshot::render(room_of(&detail));
    assert!(
        detail_text.contains("Priya Nair"),
        "guest title is resolved: {detail_text}"
    );
    assert!(
        !detail_text.contains(PERSON_ID),
        "guest ids stay out of member-facing copy"
    );
    snapshot::assert_room("calendar_event_detail", room_of(&detail));

    // Snooze alert from event detail.
    let snoozed = send(&handle, detail.instance, tap("alert/snooze")).remove(0);
    assert!(snapshot::render(room_of(&snoozed)).contains("Snoozed until"));

    // Import .ics flow.
    let import_room = open(&handle, "calendar/import-ics", "calendar", false);
    let ics = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:picnic-20260615@example.test\r\nSUMMARY:Imported Picnic\r\nDTSTART:20260615T160000Z\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    let _ = send(
        &handle,
        import_room.instance,
        text_change("field/ics", 1, ics),
    );
    let imported = send(&handle, import_room.instance, tap("form/save")).remove(0);
    let status = room_of(&imported).status_line.as_ref().expect("status");
    assert_eq!(status.sentence, "Imported 1 event");
    assert_eq!(
        status.action_label, "Undo",
        "one atomic ICS import offers one guarded Undo"
    );
    let undo_selector = status.action_selector_id.clone();
    let event_count = || {
        let path = handle
            .with_vault(|vault| Ok(vault.path().to_owned()))
            .expect("vault path");
        let reader = Reader::open(path).expect("registered read reader");
        let mut args = Args::new().text("kind", "event");
        let mut count = 0;
        loop {
            let page = reader
                .run(&entity_reads::TITLES_BY_KIND_PAGE, &args)
                .expect("event titles are readable");
            for entity in page.rows {
                if entity.title == "Imported Picnic"
                    && !reader
                        .run(&calendar_reads::BY_ID, &Args::new().text("id", entity.id))
                        .expect("event details are readable")
                        .rows
                        .is_empty()
                {
                    count += 1;
                }
            }
            let Some(cursor) = page.next else { break };
            args = args.after(cursor);
        }
        count
    };
    assert!(
        event_count() > 0,
        "the imported event is present before Undo"
    );
    let undone = send(&handle, imported.instance, tap(&undo_selector)).remove(0);
    assert!(room_of(&undone).status_line.is_some());
    assert_eq!(event_count(), 0, "Undo removes the imported event");

    // Trash calendar confirm names held event count.
    let confirm = open(
        &handle,
        &format!("calendar/calendar/{CAL_ID}/trash-confirm"),
        "calendar",
        false,
    );
    let ctext = snapshot::render(room_of(&confirm));
    assert!(ctext.contains("2 events"), "{ctext}");
}

#[test]
fn calendar_year_uses_one_day_count_projection_with_full_day_labels() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    seed_world(&handle);
    let root = open(&handle, "calendar", "calendar", true);
    let year_selector = room_of(&root)
        .header
        .as_ref()
        .into_iter()
        .flat_map(|header| header.keys.iter())
        .filter_map(|key| key.menu.as_ref())
        .flat_map(|menu| menu.sections.iter())
        .flat_map(|section| section.items.iter())
        .find(|item| item.selector_id == "key/view/menu/year")
        .expect("Year is a real option of the layout key");
    assert!(year_selector.enabled);
    let year = send(&handle, root.instance, tap("key/view/menu/year")).remove(0);
    let Some(wire::room::State::Ready(ready)) = room_of(&year).state.as_ref() else {
        panic!("year calendar is ready")
    };
    let grid = ready
        .blocks
        .iter()
        .find_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::CalendarGrid(grid)) => Some(grid),
            _ => None,
        })
        .expect("year date grid");
    assert_eq!(grid.days.len(), 365);
    let birthday = grid
        .days
        .iter()
        .find(|day| day.day == "2026-06-15")
        .unwrap();
    assert_eq!(
        birthday.more_count, 1,
        "the yearly birthday mark is counted"
    );
    assert_eq!(birthday.label, "Mon 15 Jun");
    assert_eq!(
        grid.days
            .iter()
            .find(|day| day.day == "2026-06-01")
            .unwrap()
            .month_label,
        "June"
    );
    assert_eq!(grid.range_label, "Tap a month to open it");

    let opened_month = send(
        &handle,
        year.instance,
        wire::room_event::Kind::Canvas(wire::RoomCanvasEvent {
            selector_id: grid.create_selector_id.clone(),
            kind: Some(wire::room_canvas_event::Kind::CalendarDay(
                wire::RoomCalendarPickDay {
                    day: "2026-06-01".to_owned(),
                },
            )),
        }),
    )
    .remove(0);
    let month_grid = room_of(&opened_month)
        .state
        .as_ref()
        .and_then(|state| match state {
            wire::room::State::Ready(ready) => Some(&ready.blocks),
            _ => None,
        })
        .and_then(|blocks| {
            blocks.iter().find_map(|block| match block.kind.as_ref() {
                Some(wire::room_block::Kind::CalendarGrid(grid)) => Some(grid),
                _ => None,
            })
        })
        .expect("selecting a year month opens the month grid");
    assert_eq!(month_grid.view, wire::RoomCalendarView::Month as i32);
    assert_eq!(month_grid.anchor_day, "2026-06-01");
    assert_eq!(month_grid.days.len(), 42);
    let june_15 = month_grid
        .days
        .iter()
        .find(|day| day.day == "2026-06-15")
        .expect("15 June is in the month");
    assert_eq!(
        june_15.dot_hue_keys,
        ["graphite"],
        "a month day with items carries one neutral dot (O-12)"
    );
    let empty_day = month_grid
        .days
        .iter()
        .find(|day| day.items.is_empty())
        .expect("a day with nothing on it");
    assert!(empty_day.dot_hue_keys.is_empty());
    assert_eq!(
        month_grid.days.iter().filter(|day| day.in_scope).count(),
        30
    );
}

#[test]
fn reminders_smart_lists_subtasks_typed_date_chips_and_holder_confirm() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    seed_world(&handle);

    cmd(
        &handle,
        "task.edit",
        json!({ "id": TASK_INBOX, "title": "Pay water bill next week" }),
        "edit-inbox-task",
    );
    let versions = open(
        &handle,
        &format!("reminders/task/{TASK_INBOX}/versions"),
        "reminders",
        false,
    );
    assert!(snapshot::render(room_of(&versions)).contains("Restore"));
    let preview = send(&handle, versions.instance, tap("version/1")).remove(0);
    let restored = send(&handle, preview.instance, tap("version/restore")).remove(0);
    assert_eq!(
        room_of(&restored)
            .status_line
            .as_ref()
            .unwrap()
            .action_label,
        "Undo"
    );
    let restored_task = open(
        &handle,
        &format!("reminders/task/{TASK_INBOX}"),
        "reminders",
        false,
    );
    let restored_text = snapshot::render(room_of(&restored_task));
    assert!(restored_text.contains("Pay water bill"));
    assert!(!restored_text.contains("next week"));

    let root = open(&handle, "reminders", "reminders", true);
    snapshot::assert_room("reminders_root", room_of(&root));
    let root_text = snapshot::render(room_of(&root));
    assert!(root_text.contains("Inbox"));
    assert!(
        root_text.contains("row #list/inbox \"Inbox\" trailing=\"1\""),
        "only the one open unfiled task counts: {root_text}"
    );
    let today = open(&handle, "reminders/smart/today", "reminders", false);
    snapshot::assert_room("reminders_today", room_of(&today));
    let inbox = open(&handle, "reminders/inbox", "reminders", false);
    assert!(snapshot::render(room_of(&inbox)).contains("Pay water bill"));
    assert!(!snapshot::render(room_of(&inbox)).contains("Book flights"));

    // The Completed smart list (exercises task_by_done).
    let completed = open(&handle, "reminders/smart/completed", "reminders", false);
    assert!(snapshot::render(room_of(&completed)).contains("Book flights"));

    // Task detail with subtask (one level).
    let detail = open(
        &handle,
        &format!("reminders/task/{TASK_TODAY}"),
        "reminders",
        false,
    );
    snapshot::assert_room("reminders_task_detail", room_of(&detail));

    // Subtask detail must NOT offer "Add subtask" (N5/S6: one level only).
    let sub_detail = open(
        &handle,
        &format!("reminders/task/{TASK_SUB}"),
        "reminders",
        false,
    );
    assert!(!snapshot::render(room_of(&sub_detail)).contains("Add subtask"));

    // The inline row previews a typed date (N18); its (i) adds it and opens its details.
    let inbox = open(&handle, "reminders/inbox", "reminders", false);
    let row = send(&handle, inbox.instance, tap("key/add")).remove(0);
    let typed = send(
        &handle,
        row.instance,
        text_change("field/quick", 1, "Buy milk tomorrow"),
    )
    .remove(0);
    let ftext = snapshot::render(room_of(&typed));
    assert!(ftext.contains("Review before adding"), "{ftext}");
    assert!(ftext.contains("Tue 16 Jun"), "{ftext}");
    let details = send(&handle, typed.instance, tap("capture/info")).remove(0);
    let opened = room_of(&details);
    assert!(opened.key.starts_with("reminders/task/"), "{}", opened.key);
    let dtext = snapshot::render(opened);
    assert!(dtext.contains("Buy milk"), "{dtext}");
    assert!(!dtext.contains("Buy milk tomorrow"), "{dtext}");

    // Add subtask opens the same row under the reminder and files the subtask there.
    let detail = open(
        &handle,
        &format!("reminders/task/{TASK_TODAY}"),
        "reminders",
        false,
    );
    let row = send(&handle, detail.instance, tap("subtasks/add")).remove(0);
    let _ = send(
        &handle,
        row.instance,
        text_change("field/quick", 1, "Bring the receipt"),
    );
    let added = send(&handle, row.instance, tap("capture/return")).remove(0);
    assert_eq!(
        room_of(&added).status_line.as_ref().unwrap().sentence,
        "Reminder added"
    );
    let subs = snapshot::render(room_of(&added));
    assert!(subs.contains("Bring the receipt"), "{subs}");

    // Holder trash confirm names held task count.
    let confirm = open(
        &handle,
        &format!("reminders/list/{LIST_WORK}/trash-confirm"),
        "reminders",
        false,
    );
    let ctext = snapshot::render(room_of(&confirm));
    assert!(ctext.contains("2 tasks"), "{ctext}");
}

#[test]
fn editing_task_notes_preserves_zoned_due_and_clears_empty_optional_fields() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    const TIMED_TASK: &str = "01900000-0000-7000-8000-000000000207";
    cmd(
        &handle,
        "task.add",
        json!({
            "id": TIMED_TASK,
            "title": "Call the clinic",
            "due": "2026-12-02T09:00:00Z",
            "zone": "America/New_York",
            "url": "https://example.test/old",
            "description": "Bring the old note"
        }),
        "seed-timed-task",
    );
    let _root = open(&handle, "reminders", "reminders", true);

    let form = open(
        &handle,
        &format!("reminders/task/{TIMED_TASK}/edit"),
        "reminders",
        false,
    );
    let form_text = snapshot::render(room_of(&form));
    assert!(form_text.contains("Wed 2 Dec"), "{form_text}");
    let form = send(&handle, form.instance, text_change("field/notes", 1, "")).remove(0);
    let form = send(&handle, form.instance, text_change("field/url", 1, "")).remove(0);
    let saved = send(&handle, form.instance, tap("form/save")).remove(0);
    let status = room_of(&saved)
        .status_line
        .as_ref()
        .unwrap_or_else(|| panic!("save response: {saved:?}"));
    assert!(!status.refused, "{}", status.sentence);

    let detail = open(
        &handle,
        &format!("reminders/task/{TIMED_TASK}"),
        "reminders",
        false,
    );
    let detail_text = snapshot::render(room_of(&detail));
    assert!(
        detail_text.contains("meta=\"Wednesday 2 December\"")
            && detail_text.contains("meta=\"04:00\""),
        "{detail_text}"
    );
    assert!(
        !detail_text.contains("2026-12-02T09:00:00.000Z"),
        "{detail_text}"
    );
    assert!(!detail_text.contains("Bring the old note"), "{detail_text}");
    assert!(
        !detail_text.contains("https://example.test/old"),
        "{detail_text}"
    );
    let path = handle
        .with_vault(|vault| Ok(vault.path().to_owned()))
        .expect("vault path");
    let saved = Reader::open(path)
        .expect("reader")
        .run(&reminder_reads::BY_ID, &Args::new().text("id", TIMED_TASK))
        .expect("task read");
    let saved = saved.rows.first().expect("task row");
    assert_eq!(saved.due.as_deref(), Some("2026-12-02T09:00:00.000Z"));
    assert_eq!(saved.zone.as_deref(), Some("America/New_York"));
}

#[test]
fn reminders_use_zoned_due_day_and_display_local_time() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    const PACIFIC_TASK: &str = "01900000-0000-7000-8000-000000000208";
    cmd(
        &handle,
        "task.add",
        json!({
            "id": PACIFIC_TASK,
            "title": "Call before close",
            "due": "2026-06-16T06:00:00Z",
            "zone": "America/Los_Angeles"
        }),
        "seed-pacific-task",
    );
    let today = open(&handle, "reminders/smart/today", "reminders", false);
    let list = snapshot::render(room_of(&today));
    assert!(
        list.contains("Call before close"),
        "local day belongs in Today: {list}"
    );
    assert!(list.contains("meta=\"23:00\""), "{list}");
    assert!(!list.contains("2026-06-16T06:00"), "{list}");

    let detail = open(
        &handle,
        &format!("reminders/task/{PACIFIC_TASK}"),
        "reminders",
        false,
    );
    let detail = snapshot::render(room_of(&detail));
    assert!(
        detail.contains("meta=\"Monday 15 June\"") && detail.contains("meta=\"23:00\""),
        "{detail}"
    );
    assert!(!detail.contains("2026-06-16T06:00"), "{detail}");
}

#[test]
fn home_springboard_and_vault_wide_search_with_correction_and_containers() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    seed_world(&handle);

    let home = open(&handle, "home", "home", true);
    snapshot::assert_room("home_springboard", room_of(&home));

    // Open search and search with a 1-letter typo ("standap" -> "standup").
    let opened = send(&handle, home.instance, tap("search")).remove(0);
    let search_selector = room_of(&opened)
        .search
        .as_ref()
        .expect("search slot")
        .selector_id
        .clone();
    let search_response = send_response(
        &handle,
        opened.instance,
        text_change(&search_selector, 1, "standap"),
    );
    assert!(
        !search_response.shown.is_empty(),
        "search input should update the open search room; home instance={}, opened={:?}, response={search_response:?}",
        home.instance,
        snapshot::render(room_of(&opened))
    );
    let searched = search_response.shown.into_iter().next().unwrap();
    let search_slot = room_of(&searched).search.as_ref().expect("search slot");
    assert!(search_slot.corrected.contains("standup"), "{search_slot:?}");
    assert!(search_slot.ask.is_some());
    assert!(snapshot::render(room_of(&searched)).contains("Morning standup"));

    // Containers appear with the app that owns them.
    let container_search = send(
        &handle,
        searched.instance,
        text_change(&search_selector, 2, "Work"),
    )
    .remove(0);
    let cslot = room_of(&container_search)
        .search
        .as_ref()
        .expect("search slot");
    assert!(
        snapshot::render(room_of(&container_search)).contains(&format!("search/hit/{LIST_WORK}")),
        "{:?}",
        cslot.containers
    );
}

#[test]
fn restore_inverse_undo_restores_edited_event_and_refuses_when_changed_since() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    seed_world(&handle);

    cmd(
        &handle,
        "event.edit",
        json!({ "id": EV_STANDUP, "title": "Evening standup" }),
        "edit-event-for-version-restore",
    );
    let versions = open(
        &handle,
        &format!("calendar/event/{EV_STANDUP}/versions"),
        "calendar",
        false,
    );
    assert!(snapshot::render(room_of(&versions)).contains("Restore"));
    let preview = send(&handle, versions.instance, tap("version/1")).remove(0);
    let restored = send(&handle, preview.instance, tap("version/restore")).remove(0);
    assert_eq!(
        room_of(&restored)
            .status_line
            .as_ref()
            .unwrap()
            .action_label,
        "Undo"
    );
    let restored_event = open(
        &handle,
        &format!("calendar/event/{EV_STANDUP}"),
        "calendar",
        false,
    );
    let restored_text = snapshot::render(room_of(&restored_event));
    assert!(restored_text.contains("Morning standup"));
    assert!(!restored_text.contains("Evening standup"));

    // Open event detail, then push edit form, rename it, and save.
    let _detail = open(
        &handle,
        &format!("calendar/event/{EV_STANDUP}"),
        "calendar",
        true,
    );
    let edit = open(
        &handle,
        &format!("calendar/event/{EV_STANDUP}/edit"),
        "calendar",
        false,
    );
    let _ = send(
        &handle,
        edit.instance,
        text_change("field/title", 1, "Evening standup"),
    );
    let saved = send(&handle, edit.instance, tap("form/save")).remove(0);
    assert!(
        snapshot::render(room_of(&saved)).contains("Evening standup"),
        "{}",
        snapshot::render(room_of(&saved))
    );
    let line = room_of(&saved).status_line.as_ref().expect("status line");
    assert!(
        !line.action_selector_id.is_empty(),
        "Restore-inverse edit must offer Undo: {line:?}"
    );

    // Tap Undo directly on the revealed detail room.
    let undone = send(&handle, saved.instance, tap("status/undo")).remove(0);
    let uline = room_of(&undone).status_line.as_ref().expect("undo status");
    assert!(!uline.refused, "{uline:?}");
    assert_eq!(uline.sentence, "Undone");
    assert!(
        snapshot::render(room_of(&undone)).contains("Morning standup"),
        "{}",
        snapshot::render(room_of(&undone))
    );

    // Edit again, then mutate out-of-band so Undo refuses with CHANGED_SINCE.
    let edit2 = open(
        &handle,
        &format!("calendar/event/{EV_STANDUP}/edit"),
        "calendar",
        false,
    );
    let _ = send(
        &handle,
        edit2.instance,
        text_change("field/title", 1, "Late standup"),
    );
    let saved2 = send(&handle, edit2.instance, tap("form/save")).remove(0);
    cmd(
        &handle,
        "event.edit",
        json!({ "id": EV_STANDUP, "title": "Another edit" }),
        "external-edit",
    );
    let refused = send(&handle, saved2.instance, tap("status/undo")).remove(0);
    let rline = room_of(&refused)
        .status_line
        .as_ref()
        .expect("refused status");
    assert!(rline.refused, "{rline:?}");
    assert_eq!(
        rline.sentence,
        "This can no longer be undone: it has changed since."
    );
}

fn moment_field(shown: &wire::RoomShown, selector: &str) -> wire::RoomMoment {
    let Some(wire::room::State::Ready(ready)) = room_of(shown).state.as_ref() else {
        panic!("ready form: {shown:?}");
    };
    ready
        .blocks
        .iter()
        .filter_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::Form(form)) => Some(&form.fields),
            _ => None,
        })
        .flatten()
        .find(|field| field.selector_id == selector)
        .and_then(|field| match field.input.as_ref() {
            Some(wire::room_field::Input::Moment(moment)) => Some(moment.clone()),
            _ => None,
        })
        .expect("moment field")
}

fn moment_change(id: &str, seq: u64, value: &str) -> wire::room_event::Kind {
    wire::room_event::Kind::Change(wire::RoomChange {
        selector_id: id.to_owned(),
        seq,
        value: Some(wire::room_change::Value::Moment(value.to_owned())),
    })
}

#[test]
fn a_timed_due_keeps_its_time_through_edit_and_a_day_change() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    const FLOATING: &str = "01900000-0000-7000-8000-000000000611";
    const ZONED: &str = "01900000-0000-7000-8000-000000000612";
    cmd(
        &handle,
        "task.add",
        json!({ "id": FLOATING, "title": "Send the lease", "due": "2026-11-30T11:00" }),
        "seed-floating-due",
    );
    cmd(
        &handle,
        "task.add",
        json!({
            "id": ZONED, "title": "Call the bank",
            "due": "2026-11-30T05:30:00Z", "zone": "Asia/Kolkata"
        }),
        "seed-zoned-due",
    );
    let path = handle
        .with_vault(|vault| Ok(vault.path().to_owned()))
        .expect("vault path");
    let stored = |id: &str| {
        Reader::open(&path)
            .expect("reader")
            .run(&reminder_reads::BY_ID, &Args::new().text("id", id))
            .expect("task read")
            .rows
            .into_iter()
            .next()
            .expect("task row")
    };

    for (id, expected_due, expected_zone) in [
        (FLOATING, "2026-12-01T11:00", None),
        (ZONED, "2026-12-01T05:30:00.000Z", Some("Asia/Kolkata")),
    ] {
        let form = open(
            &handle,
            &format!("reminders/task/{id}/edit"),
            "reminders",
            false,
        );
        let due = moment_field(&form, "field/due");
        assert_eq!(due.kind, wire::RoomMomentKind::DayTime as i32);
        assert_eq!(due.value, "2026-11-30T11:00");
        assert!(due.display.contains("11:00"), "{}", due.display);

        let untouched = send(&handle, form.instance, tap("form/save")).remove(0);
        let status = room_of(&untouched).status_line.as_ref().expect("status");
        assert!(!status.refused, "{}", status.sentence);
        assert_eq!(
            stored(id).due_timing.as_deref(),
            Some(if expected_zone.is_some() {
                "zoned"
            } else {
                "floating"
            })
        );

        let form = open(
            &handle,
            &format!("reminders/task/{id}/edit"),
            "reminders",
            false,
        );
        let _ = send(
            &handle,
            form.instance,
            moment_change("field/due", 1, "2026-12-01T11:00"),
        );
        let saved = send(&handle, form.instance, tap("form/save")).remove(0);
        let status = room_of(&saved).status_line.as_ref().expect("status");
        assert!(!status.refused, "{}", status.sentence);
        let task = stored(id);
        assert_eq!(task.due.as_deref(), Some(expected_due));
        assert_eq!(task.zone.as_deref(), expected_zone);
    }
}

#[test]
fn a_reminder_added_from_the_inbox_is_filed_in_the_inbox() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    cmd(
        &handle,
        "container.create",
        json!({ "id": LIST_WORK, "kind": "task_list", "title": "Work" }),
        "seed-list",
    );

    let inbox = open(&handle, "reminders/inbox", "reminders", true);
    let row = send(&handle, inbox.instance, tap("key/add")).remove(0);
    let page = snapshot::render(room_of(&row));
    assert!(
        page.contains("#field/quick"),
        "the inline row opens:\n{page}"
    );
    let _ = send(
        &handle,
        row.instance,
        text_change("field/quick", 1, "Buy stamps"),
    );
    let saved = send(&handle, row.instance, tap("capture/return")).remove(0);
    let status = room_of(&saved).status_line.as_ref().expect("status");
    assert!(!status.refused, "{}", status.sentence);
    let next = snapshot::render(room_of(&saved));
    assert!(
        next.contains("#field/quick"),
        "Return opens the next row:\n{next}"
    );

    let path = handle
        .with_vault(|vault| Ok(vault.path().to_owned()))
        .expect("vault path");
    let inbox = Reader::open(path)
        .expect("reader")
        .run(&reminder_reads::INBOX, &Args::new())
        .expect("inbox read");
    assert!(
        inbox.rows.iter().any(|task| task.title == "Buy stamps"),
        "{:?}",
        inbox.rows
    );
}

#[test]
fn home_calendar_widget_words_timed_and_all_day_events() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    cmd(
        &handle,
        "event.propose",
        json!({
            "id": EV_STANDUP,
            "title": "Dentist",
            "starts": "2026-06-15T17:30",
            "ends": "2026-06-15T18:15",
            "timing": "floating"
        }),
        "seed-timed",
    );
    cmd(
        &handle,
        "event.propose",
        json!({
            "id": EV_INVITE,
            "title": "Rent due",
            "starts": "2026-06-15",
            "ends": "2026-06-15",
            "timing": "all-day"
        }),
        "seed-all-day",
    );
    let home = snapshot::render(room_of(&open(&handle, "home", "home", true)));
    assert!(
        home.contains("\"Dentist\" span=\"17:30 – 18:15\""),
        "a timed event reads from – to: {home}"
    );
    assert!(
        home.contains("\"Rent due\" span=\"All day\""),
        "an all-day event says All day: {home}"
    );
}

#[test]
fn the_home_reminders_widget_counts_what_today_counts() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    seed_world(&handle);

    let home = snapshot::render(room_of(&open(&handle, "home", "home", true)));
    let reminders = snapshot::render(room_of(&open(&handle, "reminders", "reminders", true)));
    let today = reminders
        .lines()
        .find(|line| line.contains("#smart/today"))
        .and_then(|line| line.split("count=\"").nth(1))
        .and_then(|rest| rest.split('"').next())
        .expect("the Today tile has a count");
    assert!(
        home.contains(&format!("hue=\"reminders\" count=\"{today} today\"")),
        "Home's Reminders widget counts Today's {today}: {home}"
    );
}

#[test]
fn calendar_list_reads_like_its_board() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    seed_world(&handle);
    let root = open(&handle, "calendar", "calendar", true);
    let list = send(&handle, root.instance, tap("key/view/menu/list")).remove(0);
    let room = room_of(&list);
    let header = room.header.as_ref().expect("a header");
    assert!(
        header.lead.is_some(),
        "List has the month chip, as Day does"
    );
    assert_eq!(header.subtitle, "From today");
    let Some(wire::room::State::Ready(ready)) = room.state.as_ref() else {
        panic!("the list is ready")
    };
    assert!(
        !ready
            .blocks
            .iter()
            .any(|block| matches!(block.kind, Some(wire::room_block::Kind::CalendarGrid(_)))),
        "no empty canvas sits above the first day (L-10)"
    );
    let today = ready
        .blocks
        .iter()
        .find_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::Section(section)) => Some(section),
            _ => None,
        })
        .expect("the first day");
    assert_eq!(today.style, wire::RoomSectionStyle::Day as i32);
    let titles: Vec<&str> = today
        .blocks
        .iter()
        .filter_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::Row(row)) => Some(row.title.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        titles.first().copied(),
        Some("Send invoice"),
        "all-day items lead the day: {titles:?}"
    );
}

#[test]
fn a_calendars_info_key_opens_its_calendar() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    seed_world(&handle);
    let page = open(&handle, "calendar/calendars", "calendar", true);
    let shown = send(&handle, page.instance, tap(&format!("cal/{CAL_ID}/info")));
    let keys: Vec<&str> = shown
        .iter()
        .filter_map(|shown| shown.room.as_ref())
        .map(|room| room.key.as_str())
        .collect();
    assert!(
        keys.contains(&format!("calendar/calendar/{CAL_ID}/edit").as_str()),
        "{keys:?}"
    );
    let edit = shown
        .iter()
        .filter_map(|shown| shown.room.as_ref())
        .find(|room| room.key.ends_with("/edit"))
        .expect("the calendar's page");
    assert!(
        matches!(edit.state, Some(wire::room::State::Ready(_))),
        "{edit:?}"
    );
}

#[test]
fn calendar_list_reaches_past_its_first_two_weeks() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    seed_world(&handle);
    let root = open(&handle, "calendar", "calendar", true);
    let list = send(&handle, root.instance, tap("key/view/menu/list")).remove(0);
    let sections = |shown: &wire::RoomShown| -> Vec<wire::RoomSection> {
        let Some(wire::room::State::Ready(ready)) = room_of(shown).state.as_ref() else {
            panic!("the list is ready")
        };
        ready
            .blocks
            .iter()
            .filter_map(|block| match block.kind.as_ref() {
                Some(wire::room_block::Kind::Section(section)) => Some(section.clone()),
                _ => None,
            })
            .collect()
    };
    let first = sections(&list);
    assert!(
        !first
            .iter()
            .any(|s| s.selector_id == "section/day/2026-06-29"),
        "the first window is two weeks"
    );
    let more = first
        .last()
        .map(|s| s.next_page_selector_id.clone())
        .filter(|id| !id.is_empty())
        .expect("the last day offers the next two weeks");
    let longer = send(&handle, list.instance, tap(&more)).remove(0);
    let header = room_of(&longer).header.as_ref().expect("a header");
    assert_eq!(
        header.subtitle, "From today",
        "the window grows, its start stays"
    );
    assert!(
        sections(&longer)
            .iter()
            .any(|s| s.selector_id == "section/day/2026-06-29"),
        "the standup's third week is now listed"
    );
}

fn ready_blocks(shown: &wire::RoomShown) -> &[wire::RoomBlock] {
    match room_of(shown).state.as_ref() {
        Some(wire::room::State::Ready(ready)) => &ready.blocks,
        other => panic!("not ready: {other:?}"),
    }
}

fn calendar_grid(shown: &wire::RoomShown) -> &wire::RoomCalendarGrid {
    ready_blocks(shown)
        .iter()
        .find_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::CalendarGrid(grid)) => Some(grid),
            _ => None,
        })
        .expect("a calendar grid")
}

fn first_hero(shown: &wire::RoomShown) -> &wire::RoomHero {
    ready_blocks(shown)
        .iter()
        .find_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::Hero(hero)) => Some(hero),
            _ => None,
        })
        .expect("a hero")
}

fn pick_day(handle: &Handle, shown: &wire::RoomShown, day: &str) -> wire::RoomShown {
    let selector_id = calendar_grid(shown).create_selector_id.clone();
    send(
        handle,
        shown.instance,
        wire::room_event::Kind::Canvas(wire::RoomCanvasEvent {
            selector_id,
            kind: Some(wire::room_canvas_event::Kind::CalendarDay(
                wire::RoomCalendarPickDay {
                    day: day.to_owned(),
                },
            )),
        }),
    )
    .remove(0)
}

fn choose_lens(handle: &Handle, shown: &wire::RoomShown, lens: &str) -> wire::RoomShown {
    let room = room_of(shown);
    let selector_id = room
        .header
        .iter()
        .flat_map(|header| header.keys.iter())
        .filter_map(|key| key.menu.as_ref())
        .chain(calendar_grid(shown).view_menu.as_ref())
        .flat_map(|menu| menu.sections.iter())
        .flat_map(|section| section.items.iter())
        .find(|item| item.selector_id.ends_with(&format!("/{lens}")))
        .expect("the view menu offers the lens")
        .selector_id
        .clone();
    send(handle, shown.instance, tap(&selector_id)).remove(0)
}

#[test]
fn tapping_a_day_in_month_opens_that_day() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    seed_world(&handle);
    let root = open(&handle, "calendar", "calendar", true);
    let month = choose_lens(&handle, &root, "month");
    assert_eq!(
        calendar_grid(&month).view,
        wire::RoomCalendarView::Month as i32
    );

    let day = pick_day(&handle, &month, "2026-06-22");
    let grid = calendar_grid(&day);
    assert_eq!(grid.view, wire::RoomCalendarView::Day as i32);
    assert_eq!(grid.anchor_day, "2026-06-22");

    let reopened = open(&handle, "calendar", "calendar", true);
    assert_eq!(
        calendar_grid(&reopened).view,
        wire::RoomCalendarView::Day as i32,
        "the Day the tap opened is the lens the root remembers"
    );
}

#[test]
fn weeks_start_on_the_first_weekday_the_phone_tells() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    seed_world(&handle);
    let monday_first = open(&handle, "calendar", "calendar", true);
    assert_eq!(
        calendar_grid(&monday_first)
            .strip
            .first()
            .map(|day| day.day.as_str()),
        Some("2026-06-15"),
        "a shell that says nothing keeps Monday"
    );

    let sunday_first = room_call(
        &handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: "calendar".to_owned(),
            tab: "calendar".to_owned(),
            root: true,
            first_weekday: 7,
            ..Default::default()
        }),
    )
    .remove(0);
    let strip = &calendar_grid(&sunday_first).strip;
    assert_eq!(
        strip.first().map(|day| day.day.as_str()),
        Some("2026-06-14")
    );
    assert_eq!(strip.last().map(|day| day.day.as_str()), Some("2026-06-20"));
    assert_eq!(calendar_grid(&sunday_first).first_weekday, 7);

    let month = choose_lens(&handle, &sunday_first, "month");
    let grid = calendar_grid(&month);
    assert_eq!(grid.weekday_header, ["S", "M", "T", "W", "T", "F", "S"]);
    assert_eq!(
        grid.days.first().map(|day| day.day.as_str()),
        Some("2026-05-31")
    );
    let week = choose_lens(&handle, &month, "week");
    assert_eq!(
        calendar_grid(&week)
            .days
            .first()
            .map(|day| day.day.as_str()),
        Some("2026-06-14")
    );
}

#[test]
fn event_and_task_pages_draw_their_title_at_the_leading_edge() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    seed_world(&handle);
    let event = open(
        &handle,
        &format!("calendar/event/{EV_STANDUP}"),
        "calendar",
        false,
    );
    assert!(first_hero(&event).leading, "{:?}", first_hero(&event));
    let task = open(
        &handle,
        &format!("reminders/task/{TASK_TODAY}"),
        "reminders",
        false,
    );
    assert!(first_hero(&task).leading, "{:?}", first_hero(&task));
}

#[test]
fn every_page_of_tasks_offers_select_first_in_its_funnel() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    seed_world(&handle);
    for key in [
        "reminders/smart/today".to_owned(),
        "reminders/smart/all".to_owned(),
        "reminders/inbox".to_owned(),
        format!("reminders/list/{LIST_WORK}"),
    ] {
        let page = open(&handle, &key, "reminders", false);
        let filter = room_of(&page)
            .header
            .as_ref()
            .and_then(|header| header.filter.as_ref())
            .and_then(|filter| filter.menu.as_ref())
            .unwrap_or_else(|| panic!("{key} has a funnel"));
        let first = filter
            .sections
            .first()
            .and_then(|section| section.items.first())
            .unwrap_or_else(|| panic!("{key}'s funnel has items"));
        assert_eq!(first.label, "Select", "{key}");
        let selecting = send(&handle, page.instance, tap(&first.selector_id)).remove(0);
        assert!(
            room_of(&selecting).selection.is_some(),
            "{key}: Select enters selection mode"
        );
    }
}

#[test]
fn a_back_key_names_a_short_parent_and_is_a_bare_chevron_for_a_long_one() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    seed_world(&handle);
    let event = open(
        &handle,
        &format!("calendar/event/{EV_STANDUP}"),
        "calendar",
        false,
    );
    let back = room_of(&event)
        .header
        .as_ref()
        .and_then(|header| header.back.as_ref())
        .expect("an event page has a back key");
    assert_eq!(back.label, "Calendar");
    assert_eq!(back.shown, "Calendar");
    assert_eq!(centraid_screens::room::frame::back_shown("4 Dec"), "4 Dec");
    assert_eq!(
        centraid_screens::room::frame::back_shown("Lisbon trip packing"),
        ""
    );
    assert_eq!(
        centraid_screens::room::frame::back_shown(
            &"é".repeat(centraid_screens::room::frame::BACK_SHOWN_MAX)
        ),
        "é".repeat(centraid_screens::room::frame::BACK_SHOWN_MAX)
    );
}

#[test]
fn a_month_cell_names_what_fits_and_counts_the_rest() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    seed_world(&handle);
    for (n, hour) in [(1, "11"), (2, "16"), (3, "18")] {
        cmd(
            &handle,
            "event.propose",
            json!({
                "id": format!("01900000-0000-7000-8000-00000000090{n}"),
                "title": format!("Extra {n}"),
                "starts": format!("2026-06-15T{hour}:00"),
                "ends": format!("2026-06-15T{hour}:30"),
                "timing": "floating",
                "calendar_id": CAL_ID,
            }),
            &format!("seed-extra-{n}"),
        );
    }
    let root = open(&handle, "calendar", "calendar", true);
    let month = choose_lens(&handle, &root, "month");
    let grid = calendar_grid(&month);
    let mut overflowed = false;
    for day in &grid.days {
        let total = day.items.len() + day.more_count as usize;
        if total <= centraid_screens::room::calendar::MONTH_CELL_LINES {
            assert_eq!(day.month_shown as usize, day.items.len(), "{}", day.day);
            assert!(day.more_label.is_empty(), "{}", day.day);
        } else {
            overflowed = true;
            assert_eq!(day.month_shown, 2, "{}", day.day);
            assert_eq!(day.more_label, format!("+{}", total - 2), "{}", day.day);
        }
    }
    assert!(overflowed, "15 June holds more than a cell's lines");
    let busy = grid
        .days
        .iter()
        .find(|day| day.day == "2026-06-15")
        .expect("15 June is in the grid");
    assert!(busy.items.iter().all(|item| !item.title.is_empty()));
}

fn month_titles_on(handle: &Handle, day: &str) -> Vec<String> {
    let root = open(handle, "calendar", "calendar", true);
    let month = choose_lens(handle, &root, "month");
    calendar_grid(&month)
        .days
        .iter()
        .find(|cell| cell.day == day)
        .map(|cell| cell.items.iter().map(|item| item.title.clone()).collect())
        .unwrap_or_default()
}

fn calendars_row(shown: &wire::RoomShown) -> (wire::RoomRow, String) {
    let section = ready_blocks(shown)
        .iter()
        .find_map(|block| match &block.kind {
            Some(wire::room_block::Kind::Section(section)) => Some(section.clone()),
            _ => None,
        })
        .expect("the calendars section");
    let row = section
        .blocks
        .iter()
        .find_map(|block| match &block.kind {
            Some(wire::room_block::Kind::Row(row)) => Some(row.clone()),
            _ => None,
        })
        .expect("a calendar row");
    let all = section
        .trailing
        .map(|action| action.label)
        .unwrap_or_default();
    (row, all)
}

fn ticked(row: &wire::RoomRow) -> bool {
    matches!(
        row.mark.as_ref().and_then(|mark| mark.kind.as_ref()),
        Some(wire::room_mark::Kind::Check(check)) if check.state == wire::RoomCheckState::On as i32
    )
}

#[test]
fn a_calendar_ticked_off_is_hidden_in_every_view_until_shown_again() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    seed_world(&handle);
    assert!(month_titles_on(&handle, "2026-06-15").contains(&"Morning standup".to_owned()));

    let page = open(&handle, "calendar/calendars", "calendar", true);
    let (row, all) = calendars_row(&page);
    assert!(ticked(&row));
    assert!(!row.info_selector_id.is_empty());
    assert_eq!(all, "Hide all");
    send(&handle, page.instance, tap(&format!("cal/{CAL_ID}")));

    let page = open(&handle, "calendar/calendars", "calendar", true);
    let (row, all) = calendars_row(&page);
    assert!(!ticked(&row), "the tick is off and stays off");
    assert_eq!(all, "Show all");
    assert!(!month_titles_on(&handle, "2026-06-15").contains(&"Morning standup".to_owned()));

    let page = open(&handle, "calendar/calendars", "calendar", true);
    send(&handle, page.instance, tap("section/calendars/all"));
    let page = open(&handle, "calendar/calendars", "calendar", true);
    assert!(ticked(&calendars_row(&page).0));
    assert!(month_titles_on(&handle, "2026-06-15").contains(&"Morning standup".to_owned()));

    let page = open(&handle, "calendar/calendars", "calendar", true);
    send(&handle, page.instance, tap("section/calendars/all"));
    let page = open(&handle, "calendar/calendars", "calendar", true);
    assert!(
        !ticked(&calendars_row(&page).0),
        "Hide all ticks every calendar off"
    );
}
