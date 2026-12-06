#[path = "support/search.rs"]
mod search_support;
use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_core::{Core, CoreConfig, Handle};
use centraid_domain::{
    apps::{notes as note_reads, people as people_reads},
    read::{Args, Reader},
};
use centraid_screens::room::snapshot;
use centraid_vault::clock::{FixedClock, SeededIds};
use serde_json::json;

const WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon art";
const NOW: i64 = 1_795_687_200_000;

const PRIYA_ID: &str = "01900000-0000-7000-8000-000000000010";
const ROHAN_ID: &str = "01900000-0000-7000-8000-000000000020";
const DUP_ID: &str = "01900000-0000-7000-8000-000000000030";
const LIST_ID: &str = "01900000-0000-7000-8000-000000000040";
const BOOK_ID: &str = "01900000-0000-7000-8000-000000000050";
const NOTE_ID: &str = "01900000-0000-7000-8000-000000000060";
const EVENT_ID: &str = "01900000-0000-7000-8000-000000000070";
const TOUCH_ID: &str = "01900000-0000-7000-8000-000000000080";
const LINKED_NOTE_ID: &str = "01900000-0000-7000-8000-000000000090";

fn phone(dir: &std::path::Path) -> Handle {
    let seed = centraid_identity::RecoveryPhrase::parse(WORDS)
        .expect("the vector parses")
        .seed();
    let handle = Core::open(
        CoreConfig::new(dir.join("vault.db"))
            .with_seed(seed, 0)
            .with_clock(
                Arc::new(FixedClock::at(NOW)),
                Arc::new(SeededIds::new("people-rooms")),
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
    room_call(
        handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance,
            event: Some(wire::RoomEvent { kind: Some(kind) }),
        }),
    )
}

fn send_with_effects(
    handle: &Handle,
    instance: u64,
    kind: wire::room_event::Kind,
) -> (Vec<wire::RoomShown>, Vec<wire::ShellEffect>) {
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
        .expect("room send response exists");
    let wire::response::Kind::Room(response) = answer else {
        panic!("expected room response");
    };
    (response.shown, response.effects)
}

fn tap(id: &str) -> wire::room_event::Kind {
    wire::room_event::Kind::Tap(wire::RoomTap {
        selector_id: id.to_owned(),
    })
}

fn collect_facts(blocks: &[wire::RoomBlock], facts: &mut Vec<wire::RoomFact>) {
    for block in blocks {
        match block.kind.as_ref() {
            Some(wire::room_block::Kind::Facts(group)) => facts.extend(group.facts.clone()),
            Some(wire::room_block::Kind::Section(section)) => {
                collect_facts(&section.blocks, facts);
            }
            _ => {}
        }
    }
}

fn text_change(id: &str, seq: u64, value: &str) -> wire::room_event::Kind {
    wire::room_event::Kind::Change(wire::RoomChange {
        selector_id: id.to_owned(),
        seq,
        value: Some(wire::room_change::Value::Text(value.to_owned())),
    })
}

fn option_change(id: &str, seq: u64, value: &str) -> wire::room_event::Kind {
    wire::room_event::Kind::Change(wire::RoomChange {
        selector_id: id.to_owned(),
        seq,
        value: Some(wire::room_change::Value::Option(value.to_owned())),
    })
}

fn flag_change(id: &str, seq: u64, value: bool) -> wire::room_event::Kind {
    wire::room_event::Kind::Change(wire::RoomChange {
        selector_id: id.to_owned(),
        seq,
        value: Some(wire::room_change::Value::Flag(value)),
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

fn seed_people(handle: &Handle) {
    cmd(
        handle,
        "person.add",
        json!({
            "id": PRIYA_ID,
            "title": "Priya Nair",
            "role": "Architect",
            "org": "Studio North",
            "nickname": "Pri",
            "met": "Design week",
            "cadence_days": 14
        }),
        "seed-priya",
    );
    cmd(
        handle,
        "person.save_contact_point",
        json!({
            "id": PRIYA_ID,
            "kind": "phone",
            "value": "+1 555 010 2020",
            "label": "Mobile",
            "preferred": true
        }),
        "seed-cp-1",
    );
    cmd(
        handle,
        "person.save_contact_point",
        json!({
            "id": PRIYA_ID,
            "kind": "email",
            "value": "priya@studionorth.example",
            "label": "Work"
        }),
        "seed-cp-2",
    );
    cmd(
        handle,
        "person.add_date",
        json!({
            "id": PRIYA_ID,
            "kind": "birthday",
            "date": "1990-05-14"
        }),
        "seed-date-1",
    );
    cmd(
        handle,
        "flag.set",
        json!({ "flag": "starred", "ids": [PRIYA_ID] }),
        "seed-star-priya",
    );
    cmd(
        handle,
        "person.add",
        json!({
            "id": ROHAN_ID,
            "title": "Rohan Patel",
            "role": "Designer",
            "org": "Studio North"
        }),
        "seed-rohan",
    );
}

fn seed_timeline_and_footers(handle: &Handle) {
    cmd(
        handle,
        "container.create",
        json!({ "id": BOOK_ID, "kind": "notebook", "title": "General" }),
        "seed-book",
    );
    cmd(
        handle,
        "note.create",
        json!({
            "id": NOTE_ID,
            "title": "Kitchen plans",
            "body": "Met [[Priya Nair]] about the light wells.",
            "notebook_id": BOOK_ID
        }),
        "seed-note",
    );
    cmd(
        handle,
        "note.create",
        json!({
            "id": LINKED_NOTE_ID,
            "title": "Reference board",
            "body": "Sketches",
            "notebook_id": BOOK_ID
        }),
        "seed-linked-note",
    );
    cmd(
        handle,
        "link.add",
        json!({ "a": PRIYA_ID, "b": LINKED_NOTE_ID }),
        "seed-link",
    );
    cmd(
        handle,
        "event.propose",
        json!({
            "id": EVENT_ID,
            "title": "Site visit",
            "starts": "2026-11-28T10:00:00.000Z",
            "timing": "zoned",
            "zone": "UTC"
        }),
        "seed-event",
    );
    cmd(
        handle,
        "event.add_guest",
        json!({ "id": EVENT_ID, "person_id": PRIYA_ID }),
        "seed-guest",
    );
    cmd(
        handle,
        "touch.log",
        json!({
            "id": TOUCH_ID,
            "kind": "Call",
            "people": [PRIYA_ID],
            "notes": "Caught up on permits"
        }),
        "seed-touch",
    );
    // Edit Priya once so earlier_versions footer has a revision.
    cmd(
        handle,
        "person.edit",
        json!({ "id": PRIYA_ID, "met": "Design week 2024" }),
        "seed-edit-priya",
    );
}

#[test]
fn home_tile_opens_people_and_list_flows_work() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_people(&handle);

    let home = open(&handle, "home", "home", true);
    let people = send(&handle, home.instance, tap("tile/people")).remove(0);
    let room = people.room.as_ref().unwrap();
    assert_eq!(room.key, "people");
    snapshot::assert_room("people_list", room);
    let touch = send(&handle, people.instance, tap("tab/touch")).remove(0);
    let touch_room = touch.room.as_ref().unwrap();
    assert_eq!(touch_room.key, "people/touch");
    snapshot::assert_room("people_touch", touch_room);
    let people = send(&handle, touch.instance, tap("tab/people")).remove(0);

    // Search filters in place; Back from detail keeps search term.
    let opened_search = send(&handle, people.instance, tap("band/search")).remove(0);
    assert!(
        opened_search
            .room
            .as_ref()
            .unwrap()
            .search
            .as_ref()
            .unwrap()
            .open
    );
    let search_selector = opened_search
        .room
        .as_ref()
        .and_then(|room| room.search.as_ref())
        .expect("search field is present")
        .selector_id
        .clone();
    let searched = send(
        &handle,
        people.instance,
        text_change(&search_selector, 1, "Priya"),
    )
    .remove(0);
    assert!(snapshot::render(searched.room.as_ref().unwrap()).contains("Priya Nair"));
    assert!(
        !snapshot::render(&{
            let mut room = searched.room.clone().unwrap();
            room.status_line = None;
            room
        })
        .contains("Rohan Patel")
    );

    let detail = send(
        &handle,
        people.instance,
        tap(&format!("search/hit/{PRIYA_ID}")),
    )
    .remove(0);
    assert_eq!(
        detail.room.as_ref().unwrap().key,
        format!("person/{PRIYA_ID}")
    );
    let back = send(&handle, detail.instance, tap("back")).remove(0);
    assert_eq!(back.instance, people.instance);
    assert_eq!(
        back.room.as_ref().unwrap().search.as_ref().unwrap().term,
        "Priya"
    );

    // Close search clears term.
    let cleared = send(&handle, people.instance, tap("search/close")).remove(0);
    assert!(
        cleared
            .room
            .as_ref()
            .unwrap()
            .search
            .as_ref()
            .unwrap()
            .term
            .is_empty()
    );

    // Filter starred only.
    let starred = send(&handle, people.instance, tap("filter/starred")).remove(0);
    let starred_text = snapshot::render(starred.room.as_ref().unwrap());
    assert!(starred_text.contains("Priya Nair"));
    assert!(!starred_text.contains("Rohan Patel"));
    send(&handle, people.instance, tap("filter/clear"));

    // Trailing swipe to trash (no confirm, Undo on status line) and Undo restores!
    let trashed = send(
        &handle,
        people.instance,
        tap(&format!("row/{ROHAN_ID}/trash")),
    )
    .remove(0);
    let status = trashed.room.as_ref().unwrap().status_line.as_ref().unwrap();
    assert_eq!(status.action_label, "Undo");
    assert_eq!(status.sentence, "Rohan Patel moved to trash");
    assert!(
        !snapshot::render(&{
            let mut room = trashed.room.clone().unwrap();
            room.status_line = None;
            room
        })
        .contains("Rohan Patel")
    );

    let undone = send(&handle, people.instance, tap("status/undo")).remove(0);
    assert!(snapshot::render(undone.room.as_ref().unwrap()).contains("Rohan Patel"));

    // Select mode: bulk star in one commit, one Undo.
    let selecting = send(
        &handle,
        people.instance,
        tap(&format!("row/{ROHAN_ID}/menu/select")),
    )
    .remove(0);
    assert!(selecting.room.as_ref().unwrap().band.is_none());
    send(&handle, people.instance, tap(&format!("row/{ROHAN_ID}")));
    let bulk = send(&handle, people.instance, tap("selection/star")).remove(0);
    assert!(
        !bulk
            .room
            .as_ref()
            .unwrap()
            .selection
            .as_ref()
            .is_some_and(|s| s.on)
    );
    assert_eq!(
        bulk.room
            .as_ref()
            .unwrap()
            .status_line
            .as_ref()
            .unwrap()
            .action_label,
        "Undo"
    );
}

#[test]
fn person_detail_shows_timeline_footers_catch_up_and_date_reminder_toggle() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_people(&handle);
    seed_timeline_and_footers(&handle);

    let detail = open(&handle, &format!("person/{PRIYA_ID}"), "home", true);
    let text = snapshot::render(detail.room.as_ref().unwrap());
    assert!(text.contains("Priya Nair"));
    assert!(text.contains("Site visit"));
    assert!(text.contains("Kitchen plans"));
    assert!(text.contains("Reference board"));
    assert!(text.contains("Remind me"));
    assert!(!text.contains("Reminder on"));
    snapshot::assert_room("people_detail", detail.room.as_ref().unwrap());

    let versions = open(
        &handle,
        &format!("person/{PRIYA_ID}/versions"),
        "home",
        false,
    );
    let versions_text = snapshot::render(versions.room.as_ref().unwrap());
    assert!(
        versions_text.contains("version/"),
        "restore rows are available: {versions_text}"
    );
    let preview = send(&handle, versions.instance, tap("version/1")).remove(0);
    let restored = send(&handle, preview.instance, tap("version/restore")).remove(0);
    assert_eq!(
        restored
            .room
            .as_ref()
            .unwrap()
            .status_line
            .as_ref()
            .unwrap()
            .action_label,
        "Undo"
    );
    let _undone_restore = send(&handle, restored.instance, tap("status/undo"));
    let after_undo = open(&handle, &format!("person/{PRIYA_ID}"), "home", false);
    let after_undo_text = snapshot::render(after_undo.room.as_ref().unwrap());
    assert!(
        after_undo_text.contains("Design week 2024"),
        "Undo restores the value that was current before version restore: {after_undo_text}"
    );

    let detail = open(&handle, &format!("person/{PRIYA_ID}"), "home", true);
    let mut detail_facts = Vec::new();
    collect_facts(
        detail
            .room
            .as_ref()
            .unwrap()
            .state
            .as_ref()
            .and_then(|state| match state {
                wire::room::State::Ready(ready) => Some(ready.blocks.as_slice()),
                _ => None,
            })
            .expect("person detail is ready"),
        &mut detail_facts,
    );
    let copy_selector = detail_facts
        .iter()
        .find(|fact| fact.label == "Mobile · preferred")
        .map(|fact| fact.copy_selector_id.clone())
        .filter(|selector| !selector.is_empty())
        .expect("phone has a copy action");
    let (mut shown, effects) = send_with_effects(&handle, detail.instance, tap(&copy_selector));
    let copied = shown.remove(0);
    let copy_effect = effects
        .into_iter()
        .find(|effect| {
            matches!(
                effect.kind,
                Some(wire::shell_effect::Kind::ClipboardCopy(_))
            )
        })
        .expect("clipboard effect is returned with the Room response");
    let Some(wire::shell_effect::Kind::ClipboardCopy(copy)) = copy_effect.kind else {
        panic!("ClipboardCopy effect expected");
    };
    assert_eq!(copy.text, "+1 555 010 2020");
    assert_eq!(copy.lease_s, 60);
    assert!(!copy.clear_owned);
    assert_ne!(
        copied
            .room
            .as_ref()
            .unwrap()
            .status_line
            .as_ref()
            .map(|line| line.sentence.as_str()),
        Some("Copied")
    );
    let copied = send(
        &handle,
        detail.instance,
        wire::room_event::Kind::EffectResult(wire::ShellEffectResult {
            effect_id: copy_effect.effect_id,
            outcome: Some(wire::shell_effect_result::Outcome::Done(wire::ShellDone {})),
        }),
    )
    .remove(0);
    assert_eq!(
        copied
            .room
            .as_ref()
            .unwrap()
            .status_line
            .as_ref()
            .unwrap()
            .sentence,
        "Copied"
    );

    // One-tap Catch-up logs a touch and offers Undo.
    let caught = send(&handle, detail.instance, tap("hero/catch_up")).remove(0);
    let status = caught.room.as_ref().unwrap().status_line.as_ref().unwrap();
    assert_eq!(status.sentence, "Touch logged");
    assert_eq!(status.action_label, "Undo");

    // Share reaches the OS with the kind formatter's payload; the status appears only on ShellDone.
    let (mut shown, effects) = send_with_effects(&handle, detail.instance, tap("menu/share"));
    let shared = shown.remove(0);
    let share_effect = effects
        .into_iter()
        .find(|effect| matches!(effect.kind, Some(wire::shell_effect::Kind::Share(_))))
        .expect("share effect is returned with the Room response");
    let Some(wire::shell_effect::Kind::Share(payload)) = share_effect.kind else {
        panic!("Share effect expected");
    };
    assert_eq!(payload.items[0].text, "Priya Nair");
    assert_ne!(
        shared
            .room
            .as_ref()
            .unwrap()
            .status_line
            .as_ref()
            .map(|line| line.sentence.as_str()),
        Some("Ready to share")
    );
    let shared = send(
        &handle,
        detail.instance,
        wire::room_event::Kind::EffectResult(wire::ShellEffectResult {
            effect_id: share_effect.effect_id,
            outcome: Some(wire::shell_effect_result::Outcome::Done(wire::ShellDone {})),
        }),
    )
    .remove(0);
    assert_eq!(
        shared
            .room
            .as_ref()
            .unwrap()
            .status_line
            .as_ref()
            .unwrap()
            .sentence,
        "Ready to share"
    );

    // Trash from detail with held catch-ups pushes outlined confirm naming count.
    let confirm = send(&handle, detail.instance, tap("menu/trash")).remove(0);
    assert_eq!(
        confirm.room.as_ref().unwrap().key,
        format!("person/{PRIYA_ID}/trash-confirm")
    );
    snapshot::assert_room(
        "people_trash_person_confirm",
        confirm.room.as_ref().unwrap(),
    );
}

#[test]
fn new_and_edit_person_forms_keep_and_clear_d1_drafts() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_people(&handle);

    let new_form = open(&handle, "people/new", "home", true);
    snapshot::assert_room("people_new_form", new_form.room.as_ref().unwrap());

    // Typing persists D1 draft.
    send(
        &handle,
        new_form.instance,
        text_change("field/name", 1, "Samira Chen"),
    );
    send(
        &handle,
        new_form.instance,
        text_change("field/role", 1, "Editor"),
    );

    // Reopening a fresh new-person form restores the D1 draft.
    let reopened = open(&handle, "people/new", "home", true);
    let reopened_text = snapshot::render(reopened.room.as_ref().unwrap());
    assert!(reopened_text.contains("Samira Chen"));
    assert!(reopened_text.contains("drafted"));

    // Dirty cancel asks Discard changes?; confirmed discard clears D1 draft.
    let discard_sheet = send(&handle, reopened.instance, tap("form/cancel")).remove(0);
    assert!(snapshot::render(discard_sheet.room.as_ref().unwrap()).contains("Discard changes?"));
    send(&handle, reopened.instance, tap("confirm/yes"));

    let clean = open(&handle, "people/new", "home", true);
    assert!(!snapshot::render(clean.room.as_ref().unwrap()).contains("Samira Chen"));

    // Save creates person + clears draft.
    send(
        &handle,
        clean.instance,
        text_change("field/name", 1, "Samira Chen"),
    );
    send(&handle, clean.instance, tap("form/save"));

    let after_save = open(&handle, "people/new", "home", true);
    let after_save_text = snapshot::render(after_save.room.as_ref().unwrap());
    assert!(
        !after_save_text.contains("Samira Chen") && !after_save_text.contains("drafted"),
        "a saved person is not restored as a new-person draft: {after_save_text}"
    );

    let list = open(&handle, "people", "home", true);
    assert!(snapshot::render(list.room.as_ref().unwrap()).contains("Samira Chen"));

    // Edit form loads existing values.
    let edit = open(&handle, &format!("person/{PRIYA_ID}/edit"), "home", true);
    snapshot::assert_room("people_edit_form", edit.room.as_ref().unwrap());
}

#[test]
fn new_list_form_draft_survives_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_people(&handle);
    let form = open(&handle, "people/lists/new", "people", true);
    send(
        &handle,
        form.instance,
        text_change("field/title", 1, "Family"),
    );

    let reopened = open(&handle, "people/lists/new", "people", true);
    let text = snapshot::render(reopened.room.as_ref().unwrap());
    assert!(text.contains("Family"), "{text}");
    assert!(text.contains("drafted"), "{text}");
}

#[test]
fn person_form_preserves_yearless_leap_day_date() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let form = open(&handle, "people/new", "home", true);
    send(
        &handle,
        form.instance,
        text_change("field/name", 1, "Leap Day Friend"),
    );
    let added = send(&handle, form.instance, tap("repeat/dates/add")).remove(0);
    let date_mode = snapshot::render(added.room.as_ref().unwrap());
    assert!(date_mode.contains("toggle #field/dt_1_yearless \"Year not known\" off"));
    let yearless = send(
        &handle,
        form.instance,
        flag_change("field/dt_1_yearless", 1, true),
    )
    .remove(0);
    let yearless_form = snapshot::render(yearless.room.as_ref().unwrap());
    assert!(yearless_form.contains("text #field/dt_1_val \"Month and day\""));
    assert!(yearless_form.contains("Use --MM-DD when the year is unknown."));
    send(
        &handle,
        form.instance,
        text_change("field/dt_1_val", 1, "--02-29"),
    );
    send(&handle, form.instance, tap("form/save"));

    let path = handle
        .with_vault(|vault| Ok(vault.path().to_owned()))
        .expect("vault path");
    let reader = Reader::open(path).expect("reader");
    let person = reader
        .run(&people_reads::LIST, &Args::new())
        .expect("people list")
        .rows
        .into_iter()
        .find(|person| person.title == "Leap Day Friend")
        .expect("saved person");
    let dates = reader
        .run(
            &people_reads::DATES,
            &Args::new().text("person", &person.id),
        )
        .expect("person dates");
    assert_eq!(dates.rows.len(), 1);
    assert_eq!(dates.rows[0].date, "--02-29");
}

#[test]
fn person_new_note_uses_the_menu_label_as_title_not_body() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_people(&handle);

    let detail = open(&handle, &format!("person/{PRIYA_ID}"), "home", true);
    let created = send(&handle, detail.instance, tap("here/note")).remove(0);
    assert!(created.room.as_ref().unwrap().status_line.is_some());

    let path = handle
        .with_vault(|vault| Ok(vault.path().to_owned()))
        .expect("vault path");
    let reader = Reader::open(path).expect("reader");
    let notes = reader
        .run(&people_reads::NOTES, &Args::new().text("person", PRIYA_ID))
        .expect("person notes");
    let note_id = notes
        .rows
        .into_iter()
        .next()
        .expect("new note linked to the person")
        .0;
    let note = reader
        .run(&note_reads::BY_ID, &Args::new().text("id", &note_id))
        .expect("note detail")
        .rows
        .into_iter()
        .next()
        .expect("note exists");
    assert_eq!(note.title, "New note");
    assert!(note.body.is_empty());

    let undone = send(&handle, created.instance, tap("status/undo")).remove(0);
    assert!(undone.room.as_ref().unwrap().status_line.is_some());
    let after = Reader::open(
        handle
            .with_vault(|vault| Ok(vault.path().to_owned()))
            .expect("vault path"),
    )
    .expect("reader opens");
    assert!(
        after
            .run(&people_reads::NOTES, &Args::new().text("person", PRIYA_ID))
            .expect("person notes after UI Undo")
            .rows
            .is_empty(),
        "Undo removes the live note/About projection"
    );
    assert!(
        after
            .run(&people_reads::BY_ID, &Args::new().text("id", PRIYA_ID))
            .expect("person remains readable after UI Undo")
            .rows
            .iter()
            .any(|person| person.id == PRIYA_ID),
        "Undo must not trash the Person"
    );
    assert!(
        after
            .run(&note_reads::BY_ID, &Args::new().text("id", &note_id))
            .expect("note is not live after UI Undo")
            .rows
            .is_empty()
    );
}

#[test]
fn person_child_removals_wait_for_atomic_save_and_one_undo_restores_them() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_people(&handle);

    let edit = open(&handle, &format!("person/{PRIYA_ID}/edit"), "home", true);
    let removed_contact = send(&handle, edit.instance, tap("repeat/cp/1/remove"));
    let removed_date = send(&handle, edit.instance, tap("repeat/dt/3/remove"));
    let mut cancelled = send(&handle, edit.instance, tap("form/cancel"));
    assert_eq!(removed_contact.len(), 1);
    assert_eq!(removed_date.len(), 1);
    let discard = cancelled.remove(0);
    assert!(snapshot::render(discard.room.as_ref().unwrap()).contains("Discard changes?"));
    send(&handle, discard.instance, tap("confirm/yes"));

    let unchanged = open(&handle, &format!("person/{PRIYA_ID}/edit"), "home", true);
    let unchanged_text = snapshot::render(unchanged.room.as_ref().unwrap());
    assert!(unchanged_text.contains("priya@studionorth.example"));
    assert!(unchanged_text.contains("Mon 14 May"));

    send(&handle, unchanged.instance, tap("repeat/cp/1/remove"));
    send(&handle, unchanged.instance, tap("repeat/dt/3/remove"));
    let saved = send(&handle, unchanged.instance, tap("form/save")).remove(0);
    let saved_room = saved.room.as_ref().unwrap();
    let status = saved_room.status_line.as_ref().expect("one save status");
    assert_eq!(
        status.action_label, "Undo",
        "aggregate removal must be one undoable commit"
    );

    let restored = send(&handle, saved.instance, tap("status/undo")).remove(0);
    assert!(restored.room.as_ref().unwrap().status_line.is_some());
    let edit_again = open(&handle, &format!("person/{PRIYA_ID}/edit"), "home", true);
    let restored_text = snapshot::render(edit_again.room.as_ref().unwrap());
    assert!(restored_text.contains("priya@studionorth.example"));
    assert!(restored_text.contains("Mon 14 May"));
}

#[test]
fn person_full_form_save_refuses_when_parent_revision_changed_after_open() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_people(&handle);

    let edit = open(&handle, &format!("person/{PRIYA_ID}/edit"), "home", true);
    send(
        &handle,
        edit.instance,
        text_change("field/name", 1, "Stale local name"),
    );

    // A separate writer changes the person after the editor captured its expected revision.
    cmd(
        &handle,
        "person.edit",
        json!({ "id": PRIYA_ID, "title": "Priya Newer" }),
        "concurrent-person-edit",
    );
    let refused = send(&handle, edit.instance, tap("form/save")).remove(0);
    let status = refused
        .room
        .as_ref()
        .unwrap()
        .status_line
        .as_ref()
        .expect("stale aggregate save refusal");
    assert!(status.refused, "{:#?}", refused.room);
    let stale_form = snapshot::render(refused.room.as_ref().unwrap());
    assert!(stale_form.contains("Stale local name"), "{stale_form}");

    let latest = open(&handle, &format!("person/{PRIYA_ID}/edit"), "home", true);
    let latest_text = snapshot::render(latest.room.as_ref().unwrap());
    assert!(latest_text.contains("Priya Newer"), "{latest_text}");
    assert!(
        latest_text.contains("priya@studionorth.example"),
        "{latest_text}"
    );
    assert!(latest_text.contains("Mon 14 May"), "{latest_text}");
}

#[test]
fn person_edit_can_clear_optional_profile_fields() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_people(&handle);
    let edit = open(&handle, &format!("person/{PRIYA_ID}/edit"), "home", true);
    for (selector, seq) in [
        ("field/role", 1),
        ("field/org", 1),
        ("field/nickname", 1),
        ("field/met", 1),
    ] {
        send(&handle, edit.instance, text_change(selector, seq, ""));
    }
    send(
        &handle,
        edit.instance,
        option_change("field/cadence_every", 1, "never"),
    );
    send(&handle, edit.instance, tap("form/save"));
    let detail = Reader::open(handle.path())
        .unwrap()
        .run(&people_reads::BY_ID, &Args::new().text("id", PRIYA_ID))
        .unwrap()
        .rows
        .into_iter()
        .next()
        .unwrap();
    assert_eq!(detail.role, None);
    assert_eq!(detail.org, None);
    assert_eq!(detail.nickname, None);
    assert_eq!(detail.met, None);
    assert_eq!(detail.cadence_days, None);
}

#[test]
fn merge_confirms_and_runs_person_merge() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_people(&handle);
    cmd(
        &handle,
        "person.add",
        json!({ "id": DUP_ID, "title": "Priya N." }),
        "seed-dup",
    );

    let pick = open(&handle, &format!("person/{DUP_ID}/merge"), "home", true);
    let confirm = send(&handle, pick.instance, tap(&format!("merge/{PRIYA_ID}"))).remove(0);
    snapshot::assert_room("people_merge_confirm", confirm.room.as_ref().unwrap());

    let merged = send(&handle, confirm.instance, tap("confirm/yes")).remove(0);
    assert_eq!(
        merged.room.as_ref().unwrap().key,
        format!("person/{PRIYA_ID}")
    );

    let list = open(&handle, "people", "home", true);
    let list_text = snapshot::render(list.room.as_ref().unwrap());
    assert!(list_text.contains("Priya Nair"));
    assert!(!list_text.contains("Priya N."));
}

#[test]
fn list_members_can_be_added_removed_and_survive_list_deletion() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_people(&handle);
    cmd(
        &handle,
        "container.create",
        json!({ "id": LIST_ID, "kind": "list", "title": "Studio" }),
        "seed-list",
    );
    let lists = open(&handle, "people/lists", "people/lists", true);
    snapshot::assert_room("people_lists", lists.room.as_ref().unwrap());

    let add = open(
        &handle,
        &format!("people/list/{LIST_ID}/add"),
        "people/lists",
        false,
    );
    assert!(snapshot::render(add.room.as_ref().unwrap()).contains("Priya Nair"));
    let added = send(&handle, add.instance, tap(&format!("pick/{PRIYA_ID}")))
        .pop()
        .expect("member add returns to the list");
    assert_eq!(
        added
            .room
            .as_ref()
            .and_then(|room| room.status_line.as_ref())
            .map(|line| line.action_label.as_str()),
        Some("Undo"),
        "adding a member exposes its real Undo: {:#?}",
        added.room
    );
    send(&handle, added.instance, tap("status/undo"))
        .pop()
        .expect("Undo removes the newly added membership");
    let members_after_undo = Reader::open(handle.path())
        .unwrap()
        .run(
            &people_reads::LIST_MEMBERS,
            &Args::new().text("list", LIST_ID),
        )
        .unwrap()
        .rows;
    assert!(members_after_undo.is_empty());
    let add = open(
        &handle,
        &format!("people/list/{LIST_ID}/add"),
        "people/lists",
        false,
    );
    send(&handle, add.instance, tap(&format!("pick/{PRIYA_ID}")));

    let detail = open(
        &handle,
        &format!("people/list/{LIST_ID}"),
        "people/lists",
        false,
    );
    snapshot::assert_room("people_list_detail", detail.room.as_ref().unwrap());
    assert!(snapshot::render(detail.room.as_ref().unwrap()).contains("Priya Nair"));
    let lists = open(
        &handle,
        "people/lists",
        &format!("people/list/{LIST_ID}"),
        false,
    );
    assert!(
        snapshot::render(lists.room.as_ref().unwrap())
            .contains(&format!("#row/{LIST_ID} \"Studio\" meta=\"1 person\"")),
        "the count changes after the real member is added"
    );

    let add = open(
        &handle,
        &format!("people/list/{LIST_ID}/add"),
        "people/lists",
        false,
    );
    send(&handle, add.instance, tap(&format!("pick/{ROHAN_ID}")));
    let detail = open(
        &handle,
        &format!("people/list/{LIST_ID}"),
        "people/lists",
        false,
    );
    assert!(snapshot::render(detail.room.as_ref().unwrap()).contains("Rohan Patel"));
    let removed = send(
        &handle,
        detail.instance,
        tap(&format!("row/{ROHAN_ID}/remove")),
    )
    .remove(0);
    assert!(
        !snapshot::render(&{
            let mut room = removed.room.clone().unwrap();
            room.status_line = None;
            room
        })
        .contains("Rohan Patel")
    );
    assert!(snapshot::render(removed.room.as_ref().unwrap()).contains("Priya Nair"));
    assert_eq!(
        removed
            .room
            .as_ref()
            .and_then(|room| room.status_line.as_ref())
            .map(|line| line.action_label.as_str()),
        Some("Undo"),
        "removing a member exposes its real Undo"
    );
    let restored_member = send(&handle, removed.instance, tap("status/undo"))
        .pop()
        .expect("Undo restores membership");
    assert!(snapshot::render(restored_member.room.as_ref().unwrap()).contains("Rohan Patel"));
    let removed = send(
        &handle,
        restored_member.instance,
        tap(&format!("row/{ROHAN_ID}/remove")),
    )
    .remove(0);

    // Delete list: Priya stays live (N12)!
    send(&handle, removed.instance, tap("menu/trash_list"));
    let lists = open(&handle, "people/lists", "home", true);
    assert!(!snapshot::render(lists.room.as_ref().unwrap()).contains("Studio"));
    let people = open(&handle, "people", "home", true);
    let people_text = snapshot::render(people.room.as_ref().unwrap());
    assert!(people_text.contains("Priya Nair"));
    assert!(people_text.contains("Rohan Patel"));
}

#[test]
fn add_to_list_picker_reads_people_beyond_the_first_page() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_people(&handle);
    cmd(
        &handle,
        "container.create",
        json!({ "id": LIST_ID, "kind": "list", "title": "Studio" }),
        "seed-list-for-paging",
    );
    open(&handle, "people/lists", "people/lists", true);
    let mut last_id = String::new();
    for index in 0..55 {
        last_id = format!("01900000-0000-7000-8000-{:012x}", 0x5000 + index);
        cmd(
            &handle,
            "person.add",
            json!({"id":last_id,"title":format!("Paged person {index:03}")}),
            &format!("paged-person-{index}"),
        );
    }
    let picker = open(
        &handle,
        &format!("people/list/{LIST_ID}/add"),
        "people/lists",
        false,
    );
    let picker_text = snapshot::render(picker.room.as_ref().unwrap());
    assert!(picker_text.contains("Paged person 054"), "{picker_text}");
    let returned = send(&handle, picker.instance, tap(&format!("pick/{last_id}")))
        .pop()
        .expect("selecting a later-page person returns a room");
    let member_rows = Reader::open(handle.path())
        .unwrap()
        .run(
            &people_reads::LIST_MEMBERS,
            &Args::new().text("list", LIST_ID),
        )
        .unwrap()
        .rows;
    assert!(member_rows.iter().any(|member| member.id == last_id));
    let detail = open(
        &handle,
        &format!("people/list/{LIST_ID}"),
        "people/lists",
        true,
    );
    assert!(
        snapshot::render(detail.room.as_ref().unwrap()).contains("Paged person 054"),
        "the later-page member was added: {}",
        snapshot::render(detail.room.as_ref().unwrap())
    );
    let _ = returned;
}

#[test]
fn people_trash_restore_and_purge_have_observable_results() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_people(&handle);
    cmd(
        &handle,
        "entity.trash",
        json!({ "ids": [ROHAN_ID] }),
        "trash-rohan",
    );

    let trash = open(&handle, "people/trash", "home", true);
    snapshot::assert_room("people_trash", trash.room.as_ref().unwrap());

    let restored = send(
        &handle,
        trash.instance,
        tap(&format!("trash/{ROHAN_ID}/restore")),
    )
    .remove(0);
    assert!(
        !snapshot::render(&{
            let mut room = restored.room.clone().unwrap();
            room.status_line = None;
            room
        })
        .contains("Rohan Patel")
    );
    let people = open(&handle, "people", "home", true);
    assert!(snapshot::render(people.room.as_ref().unwrap()).contains("Rohan Patel"));

    cmd(
        &handle,
        "entity.trash",
        json!({ "ids": [ROHAN_ID] }),
        "trash-rohan-again",
    );
    let trash = open(&handle, "people/trash", "home", true);

    // Open Delete forever confirm, then confirm purge.
    let confirm = send(
        &handle,
        trash.instance,
        tap(&format!("trash/{ROHAN_ID}/purge")),
    )
    .remove(0);
    assert!(
        snapshot::render(confirm.room.as_ref().unwrap()).contains("Delete this person forever?")
    );
    let after_purge = send(&handle, confirm.instance, tap("confirm/yes")).remove(0);
    assert!(snapshot::render(after_purge.room.as_ref().unwrap()).contains("Trash is empty."));
}

#[test]
fn role_is_one_line_and_organisation_shows_only_when_set() {
    const ADA_ID: &str = "01900000-0000-7000-8000-0000000000a1";
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_people(&handle);
    cmd(
        &handle,
        "person.add",
        json!({ "id": ADA_ID, "title": "Ada Lovelace", "role": "Friend · London" }),
        "seed-ada",
    );

    let ada = open(&handle, &format!("person/{ADA_ID}/edit"), "home", true);
    let ada_text = snapshot::render(ada.room.as_ref().unwrap());
    assert!(ada_text.contains("\"Friend · London\""), "{ada_text}");
    assert!(!ada_text.contains("#field/org"), "{ada_text}");
    let saved = send(&handle, ada.instance, tap("form/save")).remove(0);
    assert!(
        !saved
            .room
            .as_ref()
            .unwrap()
            .status_line
            .as_ref()
            .unwrap()
            .refused
    );
    let detail = open(&handle, &format!("person/{ADA_ID}"), "home", true);
    assert!(snapshot::render(detail.room.as_ref().unwrap()).contains("Friend · London"));

    let priya = open(&handle, &format!("person/{PRIYA_ID}/edit"), "home", true);
    let priya_text = snapshot::render(priya.room.as_ref().unwrap());
    assert!(priya_text.contains("#field/org"), "{priya_text}");
    assert!(priya_text.contains("\"Studio North\""), "{priya_text}");

    let new = open(&handle, "people/new", "home", true);
    assert!(!snapshot::render(new.room.as_ref().unwrap()).contains("#field/org"));
}

#[test]
fn touch_tab_opens_with_logged_touches() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_people(&handle);
    cmd(
        &handle,
        "touch.log",
        json!({
            "id": TOUCH_ID,
            "kind": "Call",
            "people": [PRIYA_ID, ROHAN_ID],
            "notes": "Caught up on permits"
        }),
        "seed-shared-touch",
    );

    let people = open(&handle, "people", "people", true);
    let touch = send(&handle, people.instance, tap("tab/touch")).remove(0);
    let room = touch.room.as_ref().unwrap();
    assert_eq!(room.key, "people/touch");
    let shown = format!("{room:?}");
    assert!(
        shown.contains("Caught up on permits"),
        "the Touch page lists the logged touch: {shown}"
    );
    assert!(!shown.contains("Failed"), "the Touch page reads: {shown}");
}

#[test]
fn home_people_tile_and_the_list_footer_count_the_same_people() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_people(&handle);

    let home = snapshot::render(open(&handle, "home", "home", true).room.as_ref().unwrap());
    let count = home
        .lines()
        .find(|line| line.contains("#tile/people"))
        .and_then(|line| line.split("count=\"").nth(1))
        .and_then(|rest| rest.split('"').next())
        .expect("the People tile has a count")
        .to_owned();
    let list = snapshot::render(
        open(&handle, "people", "people", true)
            .room
            .as_ref()
            .unwrap(),
    );
    assert!(
        list.contains(&format!("prose \"{count} people")),
        "the footer counts the tile's {count}: {list}"
    );
    let people = open(&handle, "people", "people", true);
    let touch = send(&handle, people.instance, tap("tab/touch")).remove(0);
    let touch = snapshot::render(touch.room.as_ref().unwrap());
    assert!(
        touch.contains(&format!("tile \"{count}\" subtitle=\"People\"")),
        "Touch counts the tile's {count}: {touch}"
    );
}

#[test]
fn a_list_renames_in_its_own_sheet() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_people(&handle);
    cmd(
        &handle,
        "container.create",
        json!({ "id": LIST_ID, "kind": "list", "title": "Studio" }),
        "seed-list",
    );
    let sheet = open(
        &handle,
        &format!("people/list/{LIST_ID}/rename"),
        &format!("people/list/{LIST_ID}"),
        false,
    );
    let text = snapshot::render(sheet.room.as_ref().unwrap());
    assert!(text.contains("room sheet"), "{text}");
    assert!(text.contains("\"Rename list\""), "{text}");
    assert!(
        text.contains("\"Studio\""),
        "the sheet starts from the name: {text}"
    );
    send(
        &handle,
        sheet.instance,
        text_change("field/title", 1, "Family"),
    );
    send(&handle, sheet.instance, tap("form/save"));
    let list = Reader::open(handle.path())
        .unwrap()
        .run(&people_reads::LIST_BY_ID, &Args::new().text("id", LIST_ID))
        .unwrap()
        .rows
        .into_iter()
        .next()
        .unwrap();
    assert_eq!(list.title, "Family");
}

#[test]
fn person_detail_and_form_surface_tier2_fields_and_multi_org() {
    const TIER2_ID: &str = "01900000-0000-7000-8000-0000000000a2";
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_people(&handle);
    cmd(
        &handle,
        "person.add",
        json!({
            "id": TIER2_ID,
            "title": "Dr. Ada Maria Lindell, PhD",
            "prefix": "Dr.",
            "middle": "Maria",
            "suffix": "PhD",
            "org": "Brightwater",
            "department": "Platform",
            "notes": "Met at the Brighton systems summit."
        }),
        "seed-ada-tier2",
    );

    let detail = open(&handle, &format!("person/{TIER2_ID}"), "home", true);
    let rendered = snapshot::render(detail.room.as_ref().unwrap());
    assert!(
        rendered.contains("Dr. Ada Maria Lindell, PhD"),
        "{rendered}"
    );
    assert!(rendered.contains("Platform · Brightwater"), "{rendered}");
    assert!(
        rendered.contains("Met at the Brighton systems summit."),
        "{rendered}"
    );

    let form = open(&handle, &format!("person/{TIER2_ID}/edit"), "home", true);
    let form_text = snapshot::render(form.room.as_ref().unwrap());
    assert!(
        form_text.contains("#field/more \"More details\" on"),
        "tier-2 fields expand #field/more automatically:\n{form_text}"
    );
    for field in [
        "#field/prefix",
        "#field/middle",
        "#field/suffix",
        "#field/department",
        "#field/notes",
    ] {
        assert!(form_text.contains(field), "missing {field} in:\n{form_text}");
    }
    send(
        &handle,
        form.instance,
        text_change("field/department", 1, "Research"),
    );
    send(
        &handle,
        form.instance,
        text_change("field/notes", 2, "Keynote speaker."),
    );
    let saved = send(&handle, form.instance, tap("form/save")).remove(0);
    assert!(
        !saved.room.as_ref().unwrap().status_line.as_ref().unwrap().refused
    );

    let updated = Reader::open(handle.path())
        .unwrap()
        .run(&people_reads::BY_ID, &Args::new().text("id", TIER2_ID))
        .unwrap()
        .rows
        .into_iter()
        .next()
        .unwrap();
    assert_eq!(updated.department.as_deref(), Some("Research"));
    assert_eq!(updated.notes.as_deref(), Some("Keynote speaker."));
    assert_eq!(updated.prefix.as_deref(), Some("Dr."));
    assert_eq!(updated.middle.as_deref(), Some("Maria"));
    assert_eq!(updated.suffix.as_deref(), Some("PhD"));
}
