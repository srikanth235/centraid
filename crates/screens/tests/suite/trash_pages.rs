use centraid_core::rooms::RoomCtx as _;
use serde_json::json;

use super::promise_support::{command, last, phone, rendered, send, stage_bytes, tap};
use super::room_support::{open, passed, unlock_wall};

const TINY_PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x60, 0x60, 0x60, 0xf8,
    0x0f, 0x00, 0x01, 0x04, 0x01, 0x00, 0x5f, 0xe5, 0xc3, 0x4b, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

#[test]
fn every_app_trash_says_how_long_it_keeps_things() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "trash-pages");
    let apps = [
        "calendar",
        "docs",
        "health",
        "locker",
        "money",
        "notes",
        "people",
        "photos",
        "reminders",
    ];
    let wall = open(&handle, "locker", true);
    unlock_wall(&handle, &wall, passed());
    for app in apps {
        let page = rendered(&open(&handle, &format!("{app}/trash"), false));
        assert!(page.contains("Trash is empty"), "{app}: {page}");
        assert!(!page.contains("Kept for 30 days"), "{app}: {page}");
    }

    let account = command(
        &handle,
        "account.add",
        json!({ "title": "Checking", "type": "checking", "currency": "USD" }),
        "account",
    )["id"]
        .clone();
    let staged = stage_bytes(&handle, "image/png", TINY_PNG);
    let seeds = [
        (
            "calendar",
            "event.add",
            json!({ "title": "Lunch", "starts": "2026-11-26T12:00", "ends": "2026-11-26T13:00", "timing": "floating" }),
        ),
        ("docs", "document.create_text", json!({ "title": "Lease" })),
        (
            "health",
            "reading.add",
            json!({ "metric": "weight_kg", "at": "2026-11-26T08:00:00.000Z", "value": 61.0 }),
        ),
        (
            "locker",
            "locker.add_item",
            json!({ "id": "018f0000-0000-7000-8000-000000000001", "title": "Router", "type": "login" }),
        ),
        (
            "money",
            "transaction.add",
            json!({ "account_id": account, "posted_on": "2026-11-26", "amount": "12.50", "flow": "out", "title": "Espresso" }),
        ),
        (
            "notes",
            "note.add",
            json!({ "title": "Packing", "body": "Boots" }),
        ),
        ("people", "person.add", json!({ "title": "Priya Nair" })),
        (
            "photos",
            "photo.add",
            json!({ "blob": staged.content_hash, "size": staged.byte_size, "media_type": "image/png" }),
        ),
        (
            "reminders",
            "task.add",
            json!({ "title": "Renew passport" }),
        ),
    ];
    for (app, name, input) in seeds {
        let made = command(&handle, name, input, app);
        let id = made["id"]
            .as_str()
            .or_else(|| made["created_ids"][0].as_str());
        let id = id.or_else(|| made["ids"][0].as_str());
        let id = id.unwrap_or_else(|| panic!("{app}: {made}")).to_owned();
        command(
            &handle,
            "entity.trash",
            json!({ "ids": [id] }),
            &format!("trash-{app}"),
        );
        let page = rendered(&open(&handle, &format!("{app}/trash"), false));
        assert!(!page.contains("Trash is empty"), "{app}: {page}");
        assert!(page.contains("Kept for 30 days"), "{app}: {page}");
        assert!(!page.contains("Untitled"), "{app}: {page}");
    }
    let health = rendered(&open(&handle, "health/trash", false));
    assert!(health.contains("Weight · 61.0 kg"), "{health}");
    let pressure = command(
        &handle,
        "reading.add",
        json!({ "metric": "blood_pressure", "at": "2026-11-26T09:00:00.000Z", "value": 121.0, "value2": 79.0 }),
        "pressure",
    )["id"]
        .clone();
    command(
        &handle,
        "entity.trash",
        json!({ "ids": [pressure] }),
        "trash-pressure",
    );
    let health = rendered(&open(&handle, "health/trash", false));
    assert!(health.contains("Blood pressure · 121/79 mmHg"), "{health}");
    for glyph in ["Scale", "Gauge"] {
        assert!(health.contains(glyph), "{glyph}: {health}");
    }

    let unnamed = command(
        &handle,
        "transaction.add",
        json!({ "account_id": account, "posted_on": "2026-11-26", "amount": "0.01", "flow": "out"}),
        "unnamed",
    )["id"]
        .clone();
    command(
        &handle,
        "entity.trash",
        json!({ "ids": [unnamed] }),
        "trash-unnamed",
    );
    let money = rendered(&open(&handle, "money/trash", false));
    assert!(money.contains("Transaction"), "{money}");
}

fn header_of(shown: &centraid_api_proto::core_v1::RoomShown) -> String {
    shown.room.as_ref().expect("a room").key.clone()
}

#[test]
fn trashing_from_a_sheet_or_a_page_closes_it_and_offers_undo() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "trash-closes");
    let id_of = |name: &str, input| {
        command(&handle, name, input, name)["id"]
            .as_str()
            .expect("an id")
            .to_owned()
    };
    let calendar = id_of(
        "container.add",
        json!({ "kind": "calendar", "title": "Work" }),
    );
    let list = id_of(
        "container.add",
        json!({ "kind": "task_list", "title": "Chores" }),
    );
    let folder = id_of(
        "container.add",
        json!({ "kind": "folder", "title": "Papers" }),
    );
    for (under, page, confirm, yes) in [
        (
            "calendar",
            format!("calendar/calendar/{calendar}/edit"),
            format!("calendar/trash/move/{calendar}"),
            "confirm/yes",
        ),
        (
            "reminders",
            format!("reminders/list/{list}"),
            format!("reminders/trash/move/{list}"),
            "confirm/yes",
        ),
        (
            "docs",
            format!("docs/folder/{folder}"),
            format!("docs/trash/move/{folder}"),
            "confirm/yes",
        ),
    ] {
        open(&handle, under, true);
        open(&handle, &page, false);
        let sheet = open(&handle, &confirm, false);
        let after = last(send(&handle, &sheet, tap(yes)));
        assert_eq!(header_of(&after), under, "{confirm}");
        let drawn = rendered(&after);
        assert!(drawn.contains("moved to trash"), "{drawn}");
        assert!(drawn.contains("#status/undo"), "{drawn}");
    }
}

#[test]
fn the_founding_calendar_is_never_offered_to_the_trash() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "founding-calendar");
    let pages = [
        "calendar/calendars",
        "calendar/calendar/calendar:default/edit",
    ];
    for page in pages {
        let drawn = rendered(&open(&handle, page, false));
        assert!(drawn.contains("Calendar"), "{drawn}");
        assert!(!drawn.contains("Move to trash"), "{page}: {drawn}");
    }
}

#[test]
fn a_trash_confirm_says_it_cannot_be_undone_once() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "confirm-once");
    let made = command(&handle, "task.add", json!({ "title": "Old" }), "old");
    command(
        &handle,
        "entity.trash",
        json!({ "ids": [made["id"]] }),
        "go",
    );
    let event = command(
        &handle,
        "event.add",
        json!({ "title": "Old", "starts": "2026-11-26T12:00", "ends": "2026-11-26T13:00", "timing": "floating" }),
        "event",
    );
    command(
        &handle,
        "entity.trash",
        json!({ "ids": [event["id"]] }),
        "off",
    );
    for app in ["calendar", "reminders"] {
        let trash = open(&handle, &format!("{app}/trash"), true);
        let empty = rendered(&last(send(&handle, &trash, tap("trash/empty"))));
        assert_eq!(empty.matches("can’t be undone").count(), 1, "{empty}");
    }
}

fn seeded(
    handle: &centraid_core::Handle,
    name: &str,
    input: serde_json::Value,
    key: &str,
) -> String {
    command(handle, name, input, key)["id"]
        .as_str()
        .expect("an id")
        .to_owned()
}

fn trashed(handle: &centraid_core::Handle, id: &str) {
    command(
        handle,
        "entity.trash",
        json!({ "ids": [id] }),
        &format!("trash-{id}"),
    );
}

#[test]
fn body_only_notes_keep_their_first_line_through_the_delete_question() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "trash-body-only");
    for name in ["Packing list", "Packing for Lisbon"] {
        let id = seeded(
            &handle,
            "note.add",
            json!({"title": "", "body": format!("{name}\nPassport")}),
            name,
        );
        trashed(&handle, &id);
        let trash = open(&handle, "notes/trash", true);
        assert!(rendered(&trash).contains(name));
        let opened = last(send(&handle, &trash, tap(&format!("trash/{id}"))));
        assert!(rendered(&opened).contains(name));
        let asked = last(send(&handle, &opened, tap("trash/purge")));
        assert!(rendered(&asked).contains(&format!("Delete “{name}” forever?")));
    }
}

#[test]
fn a_trashed_item_opens_read_only_with_restore_and_delete_forever() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "trash-opens");
    let account = seeded(
        &handle,
        "account.add",
        json!({ "title": "Checking", "type": "checking", "currency": "USD" }),
        "account",
    );
    let items = [
        (
            "notes",
            "note.add",
            json!({ "title": "Packing", "body": "- [ ] Passport\n- [x] Charger" }),
            "Charger",
        ),
        (
            "calendar",
            "event.add",
            json!({ "title": "Lunch", "starts": "2026-11-27T12:00", "ends": "2026-11-27T13:00",
                    "timing": "floating", "location": "Cafe Lisboa" }),
            "Cafe Lisboa",
        ),
        (
            "reminders",
            "task.add",
            json!({ "title": "Renew passport", "due": "2026-11-27" }),
            "Tomorrow",
        ),
        (
            "money",
            "transaction.add",
            json!({ "account_id": account, "posted_on": "2026-11-26", "amount": "12.50", "flow": "out",
                    "title": "Espresso" }),
            "12.50",
        ),
        (
            "people",
            "person.add",
            json!({ "title": "Priya Nair", "org": "Acme" }),
            "Acme",
        ),
        (
            "docs",
            "document.create_text",
            json!({ "title": "Lease", "body_text": "Rent is due on the first." }),
            "Rent is due",
        ),
    ];
    for (app, name, input, holds) in items {
        let title = input["title"].as_str().expect("a title").to_owned();
        let id = seeded(&handle, name, input, app);
        trashed(&handle, &id);
        let trash = open(&handle, &format!("{app}/trash"), true);
        let opened = last(send(&handle, &trash, tap(&format!("trash/{id}"))));
        assert_eq!(header_of(&opened), format!("{app}/trash/open/{id}"));
        let drawn = rendered(&opened);
        for words in [
            &*title,
            holds,
            "In Trash. Erases Sat 26 Dec.",
            "Restore",
            "Delete forever",
        ] {
            assert!(drawn.contains(words), "{app} {words}: {drawn}");
        }
        for words in ["Edit", "key ", "action_bar", "menu", "check="] {
            assert!(!drawn.contains(words), "{app} {words}: {drawn}");
        }
        let back = last(send(&handle, &opened, tap("trash/restore")));
        assert_eq!(header_of(&back), format!("{app}/trash"));
        assert!(rendered(&back).contains("Trash is empty"), "{app}");
        assert!(rendered(&back).contains("#status/undo"), "{app}");

        trashed(&handle, &id);
        let trash = open(&handle, &format!("{app}/trash"), true);
        let opened = last(send(&handle, &trash, tap(&format!("trash/{id}"))));
        let asked = last(send(&handle, &opened, tap("trash/purge")));
        let drawn = rendered(&asked);
        assert!(
            drawn.contains(&format!("Delete “{title}” forever?")),
            "{drawn}"
        );
        assert!(!drawn.contains("Older backups"), "{drawn}");
        let after = last(send(&handle, &asked, tap("confirm/yes")));
        assert_eq!(header_of(&after), format!("{app}/trash"));
        assert!(rendered(&after).contains("Trash is empty"), "{app}");
    }
}

#[test]
fn a_trashed_locker_item_opens_behind_the_unlock_and_never_shows_a_secret() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "trash-locker");
    let item = "019a1111-1111-7111-8111-222222222222";
    handle.locker_unlock().expect("unlock to seed");
    super::room_support::add_login(
        &handle,
        item,
        "GitHub",
        &centraid_vault::commands::locker::field_id_of(item, "password"),
        "never-render-this",
    );
    trashed(&handle, item);
    handle.locker_lock().expect("lock");
    let page = format!("locker/trash/open/{item}");
    let closed = rendered(&open(&handle, &page, false));
    assert!(!closed.contains("GitHub"), "{closed}");

    let wall = open(&handle, "locker", true);
    unlock_wall(&handle, &wall, passed());
    let opened = open(&handle, &page, false);
    assert!(opened.room.as_ref().expect("room").secure);
    let drawn = rendered(&opened);
    assert!(
        drawn.contains("GitHub") && drawn.contains("Restore"),
        "{drawn}"
    );
    assert!(drawn.contains("••••"), "{drawn}");
    assert!(!drawn.contains("never-render-this"), "{drawn}");
    assert!(!drawn.contains("reveal"), "{drawn}");
    let elsewhere = rendered(&open(&handle, &format!("notes/trash/open/{item}"), true));
    assert!(!elsewhere.contains("GitHub"), "{elsewhere}");
}

#[test]
fn a_holder_says_what_it_is_and_what_went_with_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "trash-holders");
    let holders = [
        (
            "notes",
            "notebook",
            "note.add",
            "Its 2 notes",
            "Notebook, 2 notes",
        ),
        (
            "docs",
            "folder",
            "document.create_text",
            "Its 2 documents",
            "Folder, 2 documents",
        ),
        (
            "reminders",
            "task_list",
            "task.add",
            "Its 2 reminders",
            "List, 2 reminders",
        ),
    ];
    for (app, kind, add, goes, line) in holders {
        let holder = seeded(
            &handle,
            "container.add",
            json!({ "kind": kind, "title": "Travel" }),
            kind,
        );
        let asked = rendered(&open(&handle, &format!("{app}/trash/move/{holder}"), false));
        assert!(
            asked.contains("body=\"You can restore it for 30 days.\""),
            "{asked}"
        );
        for title in ["First", "Second"] {
            let member = seeded(
                &handle,
                add,
                json!({ "title": title }),
                &format!("{kind}-{title}"),
            );
            command(
                &handle,
                "entity.move",
                json!({ "ids": [member], "parent": holder }),
                &format!("{kind}-{title}-in"),
            );
        }
        open(&handle, app, true);
        let asked = open(&handle, &format!("{app}/trash/move/{holder}"), false);
        let drawn = rendered(&asked);
        assert!(drawn.contains("Move “Travel” to trash?"), "{drawn}");
        assert!(
            drawn.contains(&format!(
                "{goes} move too. You can restore them for 30 days."
            )),
            "{drawn}"
        );
        last(send(&handle, &asked, tap("confirm/yes")));
        let trash = rendered(&open(&handle, &format!("{app}/trash"), true));
        assert!(trash.contains(&format!("detail=\"{line}\"")), "{trash}");
        assert_eq!(trash.matches("Travel").count(), 1, "{trash}");
        let opened = rendered(&open(&handle, &format!("{app}/trash/open/{holder}"), false));
        assert!(
            opened.contains("First") && opened.contains("Second"),
            "{opened}"
        );
        let purge = rendered(&open(
            &handle,
            &format!("{app}/trash/purge/{holder}"),
            false,
        ));
        assert!(
            purge.contains(&format!("{goes} are deleted too. This can’t be undone.")),
            "{purge}"
        );
        let list = open(&handle, &format!("{app}/trash"), true);
        let prompt = last(send(&handle, &list, tap("trash/empty")));
        let empty = rendered(&prompt);
        assert!(
            empty.contains("3 items are deleted. This can’t be undone."),
            "{empty}"
        );
        let after = last(send(&handle, &prompt, tap("confirm/yes")));
        let room = after.room.expect("the list");
        assert_eq!(
            room.status_line.expect("receipt").sentence,
            "3 items deleted"
        );
    }
}

#[test]
fn empty_trash_counts_a_contacts_file_with_the_person_and_leaves_it_out_of_docs() {
    let dir = tempfile::tempdir().expect("tempdir");
    let h = phone(dir.path(), "trash-contact-file");
    let person = seeded(&h, "person.add", json!({"title":"Ada"}), "contact");
    let file = stage_bytes(&h, "application/pdf", b"attached");
    seeded(
        &h,
        "document.add",
        json!({"title":"Attached","media_type":"application/pdf","blob":file.content_hash,
               "size":file.byte_size,"home":person}),
        "attached",
    );
    let other = seeded(&h, "document.create_text", json!({"title":"Solo"}), "solo");
    trashed(&h, &person);
    trashed(&h, &other);

    for (app, warning, receipt) in [
        ("docs", "1 item is deleted.", "1 item deleted"),
        ("people", "2 items are deleted.", "2 items deleted"),
    ] {
        let page = open(&h, &format!("{app}/trash"), true);
        let prompt = last(send(&h, &page, tap("trash/empty")));
        let drawn = rendered(&prompt);
        assert!(drawn.contains(warning), "{drawn}");
        let after = last(send(&h, &prompt, tap("confirm/yes")));
        let room = after.room.expect("the list");
        assert_eq!(room.status_line.expect("receipt").sentence, receipt);
    }
}

#[test]
fn empty_people_trash_counts_readings_deleted_with_the_person() {
    let dir = tempfile::tempdir().expect("tempdir");
    let h = phone(dir.path(), "trash-contact-reading");
    let person = seeded(&h, "person.add", json!({"title":"Ada"}), "contact");
    command(
        &h,
        "reading.add",
        json!({"person_id":person,"metric":"weight_kg","at":"2026-11-26T08:00:00.000Z","value":61.0}),
        "reading",
    );
    trashed(&h, &person);
    let page = open(&h, "people/trash", true);
    let prompt = last(send(&h, &page, tap("trash/empty")));
    let drawn = rendered(&prompt);
    assert!(drawn.contains("2 items are deleted."), "{drawn}");
    let after = last(send(&h, &prompt, tap("confirm/yes")));
    let room = after.room.expect("the list");
    assert_eq!(
        room.status_line.expect("receipt").sentence,
        "2 items deleted"
    );
}

#[test]
fn money_trash_never_promises_to_erase_an_account_with_a_restored_payment() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "trash-restored-payment");
    let account = seeded(
        &handle,
        "account.add",
        json!({"title":"Checking","type":"checking","currency":"USD"}),
        "account",
    );
    let add = |title| {
        seeded(
            &handle,
            "transaction.add",
            json!({"account_id":account,"posted_on":"2026-11-26","amount": "12.50", "flow": "out","title":title}),
            title,
        )
    };
    let kept = add("River");
    let other = add("Grove");
    let grouped = add("Maple");
    trashed(&handle, &kept);
    trashed(&handle, &other);
    trashed(&handle, &account);
    command(
        &handle,
        "entity.restore",
        json!({"id":kept}),
        "restore-payment",
    );

    let trash = open(&handle, "money/trash", true);
    let drawn = rendered(&trash);
    assert!(drawn.contains("Kept for restored transactions"), "{drawn}");
    let opened = last(send(&handle, &trash, tap(&format!("trash/{account}"))));
    let detail = rendered(&opened);
    assert!(detail.contains("Restore the account"), "{detail}");
    assert!(
        !detail.contains("Delete forever") && !detail.contains("Erases"),
        "{detail}"
    );
    let stale = rendered(&open(
        &handle,
        &format!("money/trash/purge/{account}"),
        false,
    ));
    assert!(!stale.contains("confirm/yes"), "{stale}");

    let trash = open(&handle, "money/trash", true);
    let empty = last(send(&handle, &trash, tap("trash/empty")));
    let confirm = rendered(&empty);
    assert!(confirm.contains("2 items are deleted."), "{confirm}");
    assert!(
        confirm.contains("Accounts with restored transactions stay in trash."),
        "{confirm}"
    );
    let after = last(send(&handle, &empty, tap("confirm/yes")));
    let remaining = rendered(&after);
    let room = after.room.expect("the list");
    assert_eq!(
        room.status_line.expect("receipt").sentence,
        "2 items deleted"
    );
    assert!(remaining.contains("Checking"), "{remaining}");
    assert!(
        !remaining.contains("Empty trash") && !remaining.contains("Grove"),
        "{remaining}"
    );
    let opened = rendered(&open(
        &handle,
        &format!("money/trash/open/{account}"),
        false,
    ));
    assert!(
        !opened.contains("Maple") && !opened.contains(&grouped),
        "{opened}"
    );
}
