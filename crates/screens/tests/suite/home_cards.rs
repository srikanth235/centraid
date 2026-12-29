//! What Home's cards say of what is coming, of what is empty and of notes nobody wrote.

use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use centraid_vault::Principal;
use centraid_vault::commands::Registry;
use serde_json::json;

use super::room_support::{command, first, key_of, open, phone, room_call, tap};

fn home(handle: &Handle) -> wire::RoomShown {
    let shown = open(handle, "home", true);
    match key_of(&shown) {
        "home" if shown.room.as_ref().is_some_and(has_cards) => shown,
        "connect" => first(tap(handle, shown.instance, "connect/continue")),
        _ => {
            let next = first(tap(handle, shown.instance, "welcome/start"));
            if key_of(&next) == "connect" {
                first(tap(handle, next.instance, "connect/continue"))
            } else {
                next
            }
        }
    }
}

fn blocks(room: &wire::Room) -> &[wire::RoomBlock] {
    match &room.state {
        Some(wire::room::State::Ready(ready)) => &ready.blocks,
        other => panic!("not ready: {other:?}"),
    }
}

fn has_cards(room: &wire::Room) -> bool {
    matches!(&room.state, Some(wire::room::State::Ready(ready)) if ready
        .blocks
        .iter()
        .any(|block| matches!(block.kind, Some(wire::room_block::Kind::Widgets(_)))))
}

pub fn card(shown: &wire::RoomShown, key: &str) -> wire::RoomWidget {
    blocks(shown.room.as_ref().expect("room"))
        .iter()
        .find_map(|block| match &block.kind {
            Some(wire::room_block::Kind::Widgets(widgets)) => widgets
                .widgets
                .iter()
                .find(|widget| widget.widget_key == key)
                .cloned(),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no {key} card"))
}

fn day(widget: &wire::RoomWidget) -> &wire::RoomWidgetDay {
    match &widget.face {
        Some(wire::room_widget::Face::Day(day)) => day,
        other => panic!("not a day: {other:?} {}", widget.invite),
    }
}

fn setup(shown: &wire::RoomShown) -> bool {
    blocks(shown.room.as_ref().expect("room"))
        .iter()
        .any(|block| matches!(block.kind, Some(wire::room_block::Kind::Setup(_))))
}

fn made(handle: &Handle, name: &str, input: serde_json::Value, key: &str) -> String {
    command(handle, name, input, key)["id"]
        .as_str()
        .expect("an id")
        .to_owned()
}

fn starters(handle: &Handle) {
    let registry = Registry::with_system_commands().expect("commands");
    let report = handle
        .with_vault(|vault| {
            Ok(centraid_core::starters::write(
                vault,
                &registry,
                &Principal::owner("founding"),
            ))
        })
        .expect("the vault");
    assert!(report.refused.is_empty(), "{report:?}");
}

#[test]
fn a_starter_note_is_on_no_card_and_in_no_count() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "cards-starters");
    starters(&handle);
    command(&handle, "person.add", json!({ "title": "Ada" }), "ada");
    let notes = card(&home(&handle), "notes");
    assert_eq!(notes.invite, "Write your first note", "{notes:?}");

    command(
        &handle,
        "note.create",
        json!({ "title": "Groceries", "body": "milk" }),
        "groceries",
    );
    starters(&handle);
    let notes = card(&home(&handle), "notes");
    let Some(wire::room_widget::Face::Line(line)) = &notes.face else {
        panic!("{notes:?}");
    };
    assert_eq!(line.title, "Groceries", "a newer starter is not news");
}

#[test]
fn home_and_notes_say_the_same_number_of_notes() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "cards-count");
    starters(&handle);
    for at in 0..53 {
        command(
            &handle,
            "note.create",
            json!({ "title": format!("Note {at}"), "body": "words" }),
            &format!("note-{at}"),
        );
    }
    command(
        &handle,
        "note.create",
        json!({ "title": "", "body": "A day", "journal_on": "2026-11-26" }),
        "entry",
    );
    let notes = card(&home(&handle), "notes");
    assert_eq!(notes.a11y_label, "Open Notes, 53 notes");
    let page = open(&handle, "notes", true);
    let subtitle = page
        .room
        .as_ref()
        .and_then(|room| room.header.as_ref())
        .map(|header| header.subtitle.as_str());
    assert_eq!(subtitle, Some("53 notes"));
}

#[test]
fn a_calendar_with_nothing_left_today_names_the_next_event() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "cards-next-event");
    let event = |title: &str, starts: &str, ends: &str| {
        command(
            &handle,
            "event.propose",
            json!({ "title": title, "starts": starts, "ends": ends, "timing": "floating" }),
            title,
        );
    };
    event("Far away", "2027-03-01T09:00", "2027-03-01T10:00");
    let shown = card(&home(&handle), "calendar");
    let next = &day(&shown).events[0];
    assert_eq!(
        (next.title.as_str(), next.span.as_str()),
        ("Far away", "1 Mar 2027 09:00")
    );

    event("Dentist", "2026-11-27T09:00", "2026-11-27T10:00");
    let shown = card(&home(&handle), "calendar");
    let next = &day(&shown).events[0];
    assert_eq!(
        (next.title.as_str(), next.span.as_str()),
        ("Dentist", "Tomorrow 09:00")
    );
    assert_eq!(day(&shown).events.len(), 1, "one next event, not a list");
    assert_eq!(day(&shown).foot, "Thu 26 Nov");
    assert!(day(&shown).nothing.is_empty());
    assert_eq!(
        shown.a11y_label,
        "Open Calendar, Thursday 26 November, Tomorrow 09:00, Dentist"
    );
}

#[test]
fn an_event_that_repeats_is_on_the_card_like_any_other() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "cards-series");
    command(
        &handle,
        "event.propose",
        json!({ "title": "Team call", "starts": "2026-11-05T18:00", "ends": "2026-11-05T18:30",
            "timing": "floating", "rule": "FREQ=WEEKLY" }),
        "call",
    );
    let shown = card(&home(&handle), "calendar");
    let today = &day(&shown).events[0];
    assert_eq!(
        (today.title.as_str(), today.span.as_str()),
        ("Team call", "18:00 – 18:30")
    );
}

#[test]
fn reminders_with_nothing_due_today_say_what_is_next_and_how_many_have_no_date() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "cards-next-due");
    let task = |title: &str, due: Option<&str>| {
        made(
            &handle,
            "task.add",
            json!({ "title": title, "due": due }),
            title,
        )
    };
    task("Buy stamps", None);
    task("Fix the gate", None);
    let shown = card(&home(&handle), "reminders");
    assert_eq!(day(&shown).nothing, "Nothing due today");
    assert_eq!(day(&shown).foot, "2 with no date");

    task("Call the bank", Some("2026-11-27T09:00"));
    let shown = card(&home(&handle), "reminders");
    let next = &day(&shown).events[0];
    assert_eq!(
        (next.title.as_str(), next.span.as_str()),
        ("Call the bank", "Tomorrow 09:00")
    );
    assert_eq!(day(&shown).foot, "2 with no date");
    assert_eq!(
        shown.a11y_label,
        "Open Reminders, Tomorrow 09:00, Call the bank, 2 with no date"
    );
}

#[test]
fn a_health_card_with_nothing_of_today_says_so() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "cards-health");
    command(
        &handle,
        "workout.log",
        json!({ "type": "run", "starts": "2026-11-20T08:00:00.000Z",
            "ends": "2026-11-20T08:30:00.000Z" }),
        "run",
    );
    let health = card(&home(&handle), "health");
    assert_eq!(health.invite, "Nothing yet today", "{health:?}");
    assert_eq!(health.a11y_label, "Open Health, Nothing yet today");
}

#[test]
fn health_shows_the_latest_workout_on_the_members_day_until_steps_are_available() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "cards-workout");
    home(&handle);
    let health = || {
        let shown = room_call(
            &handle,
            wire::room_request::Kind::Open(wire::RoomOpen {
                key: "home".to_owned(),
                tab: "home".to_owned(),
                root: true,
                time_zone: "Asia/Kolkata".to_owned(),
                ..Default::default()
            }),
        );
        card(&shown.shown[0], "health")
    };
    let run = |starts: &str| {
        command(
            &handle,
            "workout.log",
            json!({ "type": "run", "starts": starts, "moving_s": 1_500 }),
            starts,
        );
    };
    run("2026-11-25T18:29:59.000Z");
    run("2026-11-26T18:30:00.000Z");
    assert_eq!(health().invite, "Nothing yet today");
    run("2026-11-25T18:30:00.000Z");
    assert_eq!(health().a11y_label, "Open Health, 00:00 Run");
    run("2026-11-26T04:12:00.000Z");
    let latest = health();
    let Some(wire::room_widget::Face::Glance(glance)) = latest.face else {
        panic!("missing workout on the Health card");
    };
    assert_eq!(
        (glance.figure.as_str(), glance.caption.as_str()),
        ("09:42", "Run")
    );
    assert_eq!(latest.a11y_label, "Open Health, 09:42 Run");
    command(
        &handle,
        "measurement.log",
        json!({ "day": "2026-11-26", "metric": "steps", "value": 980 }),
        "steps",
    );
    assert_eq!(health().a11y_label, "Open Health, 980 steps");
}

#[test]
fn a_document_in_a_folder_is_on_the_docs_card() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = super::promise_support::phone(dir.path(), "cards-docs");
    let folder = made(
        &handle,
        "container.create",
        json!({ "kind": "folder", "title": "Home" }),
        "folder",
    );
    let staged = super::promise_support::stage_bytes(&handle, "text/plain", b"lease");
    made(
        &handle,
        "document.add",
        json!({ "title": "Lease", "folder_id": folder, "blob": staged.content_hash,
            "size": staged.byte_size, "media_type": "text/plain" }),
        "lease",
    );
    let docs = card(&home(&handle), "docs");
    let Some(wire::room_widget::Face::Line(line)) = &docs.face else {
        panic!("{docs:?}");
    };
    assert_eq!(line.title, "Lease");
}

#[test]
fn home_previews_only_the_documents_and_photos_in_their_libraries() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = super::promise_support::phone(dir.path(), "cards-libraries");
    let note = made(
        &handle,
        "note.create",
        json!({ "title": "Travel", "body": "Tickets" }),
        "note",
    );
    let (visible, _) = super::search_rows::add_photo(&handle, "Visible", 1);
    let (archived, _) = super::search_rows::add_photo(&handle, "Archived", 2);
    command(
        &handle,
        "flag.set",
        json!({ "flag": "archived", "id": archived }),
        "archive",
    );
    let attachment = super::promise_support::stage_bytes(&handle, "text/plain", b"boarding");
    made(
        &handle,
        "document.add",
        json!({ "title": "Ticket", "home": note, "blob": attachment.content_hash,
            "size": attachment.byte_size, "media_type": "text/plain" }),
        "ticket",
    );
    let shown = home(&handle);
    let photos = card(&shown, "photos");
    assert_eq!(photos.count_label, "1");
    let Some(wire::room_widget::Face::Mosaic(mosaic)) = &photos.face else {
        panic!("{photos:?}");
    };
    assert_eq!(mosaic.thumbs.len(), 1);
    assert_eq!(mosaic.thumbs[0].r#ref, visible);
    let docs = card(&shown, "docs");
    assert!(docs.face.is_none() && docs.holds, "{docs:?}");
    command(
        &handle,
        "flag.set",
        json!({ "flag": "archived", "id": visible }),
        "hide-last",
    );
    let empty = card(&home(&handle), "photos");
    assert!(empty.face.is_none() && empty.holds, "{empty:?}");
}

#[test]
fn an_app_whose_items_are_all_in_trash_is_empty_and_not_new() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "cards-trash");
    let before = home(&handle);
    assert!(setup(&before), "day one offers to finish setting up");
    let ids = [
        made(
            &handle,
            "note.create",
            json!({ "title": "Groceries", "body": "milk" }),
            "note",
        ),
        made(&handle, "person.add", json!({ "title": "Ada" }), "person"),
        made(
            &handle,
            "event.propose",
            json!({ "title": "Lunch", "starts": "2026-11-26T12:00", "ends": "2026-11-26T13:00", "timing": "floating" }),
            "event",
        ),
        made(&handle, "task.add", json!({ "title": "Pay rent" }), "task"),
    ];
    command(&handle, "entity.trash", json!({ "ids": ids }), "trash");
    let shown = home(&handle);
    let said = |key: &str| card(&shown, key).invite;
    assert_eq!(said("notes"), "No notes");
    assert_eq!(said("people"), "No people");
    assert_eq!(said("calendar"), "Nothing coming up");
    assert_eq!(said("reminders"), "No reminders");
    assert_eq!(said("docs"), "Add a document", "Docs was never used");
    assert!(!setup(&shown), "a member who began is not on day one again");
}

#[test]
fn money_with_an_account_and_no_payment_does_not_ask_for_a_statement() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "cards-money");
    command(
        &handle,
        "account.add",
        json!({ "title": "Everyday", "currency": "EUR", "type": "checking" }),
        "account",
    );
    assert_eq!(card(&home(&handle), "money").invite, "Nothing spent");
}

fn first_use_card(page: &wire::RoomShown) -> &wire::RoomEmpty {
    blocks(page.room.as_ref().expect("room"))
        .iter()
        .find_map(|block| match &block.kind {
            Some(wire::room_block::Kind::Empty(card)) => Some(card),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no first-use card for {}", key_of(page)))
}

#[test]
fn an_empty_app_wears_the_icon_of_its_home_card() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "cards-icons");
    let shown = home(&handle);
    for (app, front) in [
        ("reminders", "reminders"),
        ("health", "health"),
        ("people", "people"),
    ] {
        let on_home = card(&shown, app).glyph.expect("an icon").icon;
        let page = open(&handle, front, true);
        let inside = first_use_card(&page).glyph.as_ref().expect("an icon");
        assert_eq!(inside.icon, on_home, "{app}");
    }
}

#[test]
fn first_use_cards_open_the_pages_they_offer() {
    use super::room_support::{passed, unlock_wall};

    for (app, destinations) in [
        ("notes", &["notes/new"][..]),
        ("docs", &["docs/add"]),
        ("money", &["money/import-csv", "money/new"]),
        ("health", &["health/connect", "health/reading/new"]),
        ("locker", &["locker/new", "import/locker"]),
    ] {
        for (index, destination) in destinations.iter().enumerate() {
            let dir = tempfile::tempdir().expect("dir");
            let handle = phone(dir.path(), "first-use");
            let mut page = open(&handle, app, true);
            if app == "locker" {
                page = unlock_wall(&handle, &page, passed());
            }
            let card = first_use_card(&page);
            let action = [&card.action, &card.also][index].as_ref().expect("button");
            assert!(action.enabled, "{app}: {}", action.label);
            let opened = first(tap(&handle, page.instance, &action.selector_id));
            assert_eq!(key_of(&opened), *destination, "{app}: {}", action.label);
        }
    }
}

#[test]
fn home_speaks_the_photos_and_videos_in_the_library_including_older_pages() {
    use super::room_support::{foreground, shown_at};

    let dir = tempfile::tempdir().expect("dir");
    let handle = super::promise_support::phone(dir.path(), "cards-media");
    let movie = super::promise_support::stage_bytes(&handle, "video/mp4", b"short clip");
    let video = made(
        &handle,
        "photo.add",
        json!({
            "form":"video", "media_type":"video/mp4", "blob":movie.content_hash,
            "size":movie.byte_size, "taken_at":"2001-03-01T10:00:00.000Z",
            "duration_s":4, "title":"Older movie"
        }),
        "movie",
    );
    let opened = home(&handle);
    let expect = |count: &str, label: &str| {
        let shown = shown_at(&foreground(&handle), "home");
        assert_eq!(shown.instance, opened.instance);
        let widget = card(&shown, "photos");
        assert_eq!(widget.count_label, count);
        assert_eq!(widget.a11y_label, label);
    };
    expect("1", "Open Photos, 1 video");
    super::search_rows::add_photo(&handle, "Today", 1);
    expect("2", "Open Photos, 1 photo, 1 video");
    for i in 2..=51 {
        super::search_rows::add_photo(&handle, &format!("Photo {i}"), i);
    }
    expect("52", "Open Photos, 51 photos, 1 video");
    expect("52", "Open Photos, 51 photos, 1 video");
    command(
        &handle,
        "flag.set",
        json!({"flag":"archived","id":video}),
        "hide-clip",
    );
    expect("51", "Open Photos, 51 photos");
    command(&handle, "entity.trash", json!({"id":video}), "trash-clip");
    expect("51", "Open Photos, 51 photos");
}
