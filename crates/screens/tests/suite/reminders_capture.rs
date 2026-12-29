//! The Reminders quick-add row against boards RemindersInboxQuickAdd and AndroidRemindersQuickAdd: the
//! toolbar floats above the keyboard, each key sets its value on the row being added and shows it in
//! the preview, and the typed date is worded as a due row is.

use centraid_api_proto::core_v1 as wire;

use serde_json::json;

use centraid_domain::apps::entity::{ATTACHMENTS, LINKED};
use centraid_domain::apps::notes::NOTE_TAGS;
use centraid_domain::apps::reminders::{self as reads, TaskSummary};
use centraid_domain::read::Args;

use crate::promise_support::{
    command, last, open, phone, push, read, rendered, send, send_all, stage_bytes, tap, text_change,
};

const ROOM: &str = "reminders/inbox/new";

fn blocks(shown: &wire::RoomShown) -> &[wire::RoomBlock] {
    match &shown.room.as_ref().expect("a room").state {
        Some(wire::room::State::Ready(ready)) => &ready.blocks,
        other => panic!("not ready: {other:?}"),
    }
}

fn section(block: &wire::RoomBlock) -> Option<&wire::RoomSection> {
    match &block.kind {
        Some(wire::room_block::Kind::Section(section)) => Some(section),
        _ => None,
    }
}

fn typed(
    handle: &centraid_core::Handle,
    shown: &wire::RoomShown,
    seq: u64,
    text: &str,
) -> wire::RoomShown {
    last(send(handle, shown, text_change("field/quick", seq, text)))
}

#[test]
fn the_bar_of_keys_is_a_top_level_pinned_section_and_not_part_of_the_row() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "capture-pinned");
    let shown = open(&handle, ROOM);
    let sections: Vec<&wire::RoomSection> = blocks(&shown).iter().filter_map(section).collect();
    let pinned: Vec<&&wire::RoomSection> = sections.iter().filter(|s| s.pinned).collect();
    assert_eq!(pinned.len(), 1, "one pinned section on the page");
    assert!(pinned[0].selector_id.ends_with("capture-keys"));
    assert!(
        sections
            .iter()
            .all(|s| s.blocks.iter().all(|block| section(block).is_none())),
        "no section nested in another, where a shell would not pin it"
    );
}

#[test]
fn the_subtask_row_on_a_details_page_pins_its_keys_at_the_page_not_in_the_subtasks() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "capture-sub");
    let task = command(&handle, "task.add", json!({ "title": "Pay rent" }), "pay")["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    let shown = push(&handle, &format!("reminders/task/{task}/edit"));
    let shown = expanded(&handle, &shown);
    let shown = last(send(&handle, &shown, tap("subtasks/add")));
    let top: Vec<&wire::RoomSection> = blocks(&shown).iter().filter_map(section).collect();
    assert_eq!(top.iter().filter(|s| s.pinned).count(), 1);
    let subtasks = top
        .iter()
        .find(|s| s.selector_id.ends_with("section/subtasks"))
        .expect("the subtasks");
    assert!(
        subtasks
            .blocks
            .iter()
            .filter_map(section)
            .all(|nested| !nested.pinned)
    );
}

#[test]
fn a_date_typed_into_the_title_is_worded_like_a_due_row_and_lights_the_date_key() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "capture-date");
    let shown = open(&handle, ROOM);
    assert!(!rendered(&shown).contains("pill \"Date\" sym=\"Calendar\" primary"));
    let shown = typed(&handle, &shown, 1, "Get passport photos tomorrow 10am");
    let page = rendered(&shown);
    assert!(
        page.contains("note=\"Saved as “Get passport photos”. Alert at due time\""),
        "{page}"
    );
    assert!(page.contains("read \"tomorrow | 10am\""), "{page}");
    assert!(
        page.contains("\"Tomorrow\" x#typed/day/keep says=\"Keep “tomorrow” as words\"")
            && page.contains("\"10:00\" x#typed/time/keep says=\"Keep “10am” as words\""),
        "{page}"
    );
    assert!(
        page.contains("pill \"Date\" sym=\"Calendar\" primary"),
        "{page}"
    );
    let shown = typed(&handle, &shown, 2, "Get passport photos 2026-12-01");
    assert!(
        rendered(&shown).contains("\"Tue 1 Dec\" x#typed/day/keep"),
        "{}",
        rendered(&shown)
    );
}

fn keys(shown: &wire::RoomShown) -> Vec<String> {
    let pinned = blocks(shown)
        .iter()
        .filter_map(section)
        .find(|s| s.pinned)
        .expect("the pinned section");
    pinned
        .blocks
        .iter()
        .filter_map(|block| match &block.kind {
            Some(wire::room_block::Kind::Actions(actions)) if actions.toolbar => {
                Some(actions.actions.iter().map(|a| a.label.clone()).collect())
            }
            _ => None,
        })
        .next()
        .expect("the toolbar")
}

fn tapped(handle: &centraid_core::Handle, shown: &wire::RoomShown, id: &str) -> wire::RoomShown {
    last(send(handle, shown, tap(id)))
}

fn added(handle: &centraid_core::Handle, shown: &wire::RoomShown) -> wire::RoomShown {
    last(send(handle, shown, tap("capture/return")))
}

fn task(handle: &centraid_core::Handle, title: &str) -> TaskSummary {
    read(handle, &reads::INBOX, &Args::new())
        .into_iter()
        .find(|row| row.title == title)
        .expect("the added reminder")
}

#[test]
fn two_save_taps_on_the_same_capture_create_one_reminder_after_reopen() {
    for second in ["key/done", "capture/return"] {
        let dir = tempfile::tempdir().expect("dir");
        let handle = phone(dir.path(), "rapid-save");
        let draft = typed(&handle, &open(&handle, ROOM), 1, "Collect tickets");
        send(&handle, &draft, tap("key/done"));
        send(&handle, &draft, tap(second));
        drop(handle);
        let handle = crate::promise_support::bare_phone(dir.path(), "rapid-reopen");
        let rows = read(&handle, &reads::INBOX, &Args::new());
        assert_eq!(rows.len(), 1, "{second}");
        assert_eq!(rows[0].title, "Collect tickets");
    }
}

#[test]
fn the_toolbar_has_no_details_key() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "capture-bar");
    let shown = open(&handle, ROOM);
    assert_eq!(
        keys(&shown),
        ["Date", "Remind", "List", "Star", "Tag", "Link", "Photo"]
    );
    let page = rendered(&shown);
    assert!(!page.contains("pill \"Details\""), "{page}");
    let shown = typed(&handle, &shown, 1, "Call the plumber");
    let shown = last(send(&handle, &shown, tap("capture/info")));
    let id = task(&handle, "Call the plumber").id;
    assert!(
        rendered(&shown).contains(&format!("reminders/task/{id}")),
        "the (i) adds the row and opens its details: {}",
        rendered(&shown)
    );
}

#[test]
fn a_day_a_time_and_a_star_are_shown_in_the_preview_and_put_on_the_reminder() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "capture-set");
    let shown = open(&handle, ROOM);
    let shown = typed(&handle, &shown, 1, "Call the plumber");
    let shown = tapped(&handle, &shown, "capture/key/date");
    let shown = tapped(&handle, &shown, "capture/key/due:tomorrow");
    let shown = tapped(&handle, &shown, "capture/key/remind");
    let shown = tapped(&handle, &shown, "capture/key/remind:09:00");
    let shown = tapped(&handle, &shown, "capture/key/star");
    let page = rendered(&shown);
    assert!(
        page.contains("Tomorrow · Remind at 09:00 · Starred"),
        "{page}"
    );
    assert!(
        page.contains("pill \"Remind\" sym=\"Bell\" primary"),
        "{page}"
    );
    let shown = added(&handle, &shown);
    let page = rendered(&shown);
    assert!(
        !page.contains("Remind at"),
        "the next row starts empty: {page}"
    );
    let row = task(&handle, "Call the plumber");
    assert!(
        row.due
            .as_deref()
            .is_some_and(|due| due.ends_with("T09:00")),
        "{row:?}"
    );
    assert!(row.starred_at.is_some(), "{row:?}");
}

#[test]
fn a_day_and_a_time_are_picked_with_the_phones_own_pickers_and_the_times_name_their_day() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "capture-picked");
    let picked = |shown: &wire::RoomShown, field: &str, value: &str| {
        last(send(
            &handle,
            shown,
            wire::room_event::Kind::Change(wire::RoomChange {
                selector_id: field.to_owned(),
                seq: 1,
                value: Some(wire::room_change::Value::Moment(value.to_owned())),
            }),
        ))
    };
    let shown = open(&handle, ROOM);
    let shown = typed(&handle, &shown, 1, "Call the plumber");
    let shown = tapped(&handle, &shown, "capture/key/remind");
    let page = rendered(&shown);
    assert!(page.contains("Remind me"), "{page}");
    assert!(!page.contains("Remind me today"), "{page}");
    let shown = tapped(&handle, &shown, "capture/key/date");
    assert!(
        rendered(&shown).contains("Pick a date"),
        "{}",
        rendered(&shown)
    );
    let shown = picked(&shown, "field/capture_day", "2026-12-03");
    let shown = tapped(&handle, &shown, "capture/key/remind");
    let page = rendered(&shown);
    assert!(page.contains("Remind me Thu 3 Dec"), "{page}");
    assert!(page.contains("Pick a time"), "{page}");
    let shown = picked(&shown, "field/capture_time", "07:45");
    let page = rendered(&shown);
    assert!(page.contains("Remind at 07:45"), "{page}");
    let _ = added(&handle, &shown);
    assert_eq!(
        task(&handle, "Call the plumber").due.as_deref(),
        Some("2026-12-03T07:45")
    );
}

#[test]
fn a_set_key_is_tapped_again_to_clear_it() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "capture-clear");
    let shown = open(&handle, ROOM);
    let shown = typed(&handle, &shown, 1, "Call the plumber");
    let shown = tapped(&handle, &shown, "capture/key/star");
    assert!(rendered(&shown).contains("note=\"Starred\""));
    let shown = tapped(&handle, &shown, "capture/key/star");
    assert!(!rendered(&shown).contains("Starred"));
    let shown = tapped(&handle, &shown, "capture/key/date");
    let shown = tapped(&handle, &shown, "capture/key/due:today");
    let shown = tapped(&handle, &shown, "capture/key/date");
    let shown = tapped(&handle, &shown, "capture/key/due:today");
    assert!(!rendered(&shown).contains("note="), "{}", rendered(&shown));
}

#[test]
fn the_list_key_files_the_reminder_in_the_chosen_list() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "capture-list");
    let list = new_list(&handle, "Errands");
    let shown = open(&handle, ROOM);
    let shown = typed(&handle, &shown, 1, "Buy stamps");
    let shown = tapped(&handle, &shown, "capture/key/list");
    let shown = tapped(&handle, &shown, &format!("capture/list/{list}"));
    assert!(
        rendered(&shown).contains("In Errands"),
        "{}",
        rendered(&shown)
    );
    let _ = added(&handle, &shown);
    let rows = read(
        &handle,
        &reads::IN_LIST,
        &Args::new().text("list_id", &list),
    );
    assert!(rows.iter().any(|row| row.title == "Buy stamps"));
}

#[test]
fn the_hash_key_types_a_hash_and_opens_the_tag_list_and_a_typed_tag_is_put_on_the_reminder() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "capture-hash");
    let shown = open(&handle, ROOM);
    let shown = typed(&handle, &shown, 1, "Buy stamps");
    let shown = tapped(&handle, &shown, "capture/key/hash");
    let page = rendered(&shown);
    assert!(page.contains("Buy stamps #"), "{page}");
    assert!(
        page.contains("trigger"),
        "the suggestion list is open: {page}"
    );
    let shown = typed(&handle, &shown, 2, "Buy stamps #errands");
    let _ = added(&handle, &shown);
    let row = task(&handle, "Buy stamps");
    let tags = read(&handle, &NOTE_TAGS, &Args::new().text("id", &row.id));
    assert!(tags.iter().any(|tag| tag.title == "errands"));
}

#[test]
fn the_note_line_is_a_faint_add_note_under_the_title_and_the_row_joins_the_list_card() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "capture-note");
    let _ = command(&handle, "task.add", json!({ "title": "Pay rent" }), "pay");
    let shown = open(&handle, ROOM);
    let page = rendered(&shown);
    assert!(
        page.contains("field/capture_notes") && page.contains("hint=\"Add note\""),
        "{page}"
    );
    let list = blocks(&shown)
        .iter()
        .filter_map(section)
        .find(|s| s.selector_id.ends_with("section/inbox"))
        .expect("the list card");
    assert!(
        list.blocks
            .last()
            .is_some_and(|block| matches!(block.kind, Some(wire::room_block::Kind::Form(_)))),
        "the row being added is the card's last row"
    );
}

#[test]
fn an_at_typed_in_the_title_opens_the_mention_list_in_the_add_row() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "capture-at");
    let shown = open(&handle, ROOM);
    let shown = typed(&handle, &shown, 1, "Call @pl");
    assert!(
        rendered(&shown).contains("trigger=\"@\""),
        "{}",
        rendered(&shown)
    );
}

#[test]
fn an_inline_pick_survives_a_card_and_restart_only_while_its_marker_remains() {
    for remove in [false, true] {
        let dir = tempfile::tempdir().expect("dir");
        let handle = phone(dir.path(), "capture-inline");
        let [alpha, beta] = ["Alpha", "Beta"].map(|name| {
            command(
                &handle,
                "note.create",
                json!({"title":name, "body":""}),
                name,
            )["id"]
                .as_str()
                .expect("a note")
                .to_owned()
        });
        let shown = typed(&handle, &open(&handle, ROOM), 1, "Review @Al");
        let shown = tapped(&handle, &shown, &format!("mention:quick/{alpha}"));
        assert!(rendered(&shown).contains("Review [[Alpha]]"));
        let shown = tapped(&handle, &shown, "capture/key/link");
        let shown = tapped(&handle, &shown, &format!("mention:quick/{beta}"));
        assert!(rendered(&shown).contains("Link · Note"));
        drop(handle);

        let handle = crate::promise_support::bare_phone(dir.path(), "capture-inline-again");
        centraid_screens::attach(&handle);
        let mut shown = open(&handle, ROOM);
        if remove {
            shown = typed(&handle, &shown, 1, "Review");
        }
        let _ = added(&handle, &shown);
        let row = task(&handle, if remove { "Review" } else { "Review Alpha" });
        let linked = read(&handle, &LINKED, &Args::new().text("id", &row.id));
        assert!(linked.contains(&beta));
        assert_eq!(linked.contains(&alpha), !remove);
    }
}

#[test]
fn distinct_notes_with_the_same_title_can_be_removed_independently_after_restart() {
    for remove in ["neither", "inline", "card", "replace"] {
        let dir = tempfile::tempdir().expect("dir");
        let handle = phone(dir.path(), "same-title");
        let [first, second] = ["first", "second"].map(|body| {
            command(
                &handle,
                "note.create",
                json!({"title":"Alpha", "body":body}),
                body,
            )["id"]
                .as_str()
                .expect("a note")
                .to_owned()
        });
        let shown = typed(&handle, &open(&handle, ROOM), 1, "Review @Al");
        let shown = tapped(&handle, &shown, &format!("mention:quick/{first}"));
        let text = if remove == "replace" {
            "Review @Al"
        } else {
            "Review [[Alpha]] @Al"
        };
        let shown = typed(&handle, &shown, 2, text);
        let shown = tapped(&handle, &shown, &format!("mention:quick/{second}"));
        assert!(rendered(&shown).contains("Review [[Alpha]]"));
        assert_eq!(
            rendered(&shown).contains("Link · Note"),
            remove != "replace"
        );
        drop(handle);

        let handle = crate::promise_support::bare_phone(dir.path(), "same-title-reopen");
        centraid_screens::attach(&handle);
        let shown = open(&handle, ROOM);
        let shown = match remove {
            "inline" => typed(&handle, &shown, 1, "Review"),
            "card" => tapped(&handle, &shown, &format!("capture/link/{second}/remove")),
            _ => shown,
        };
        let saved = added(&handle, &shown);
        let rows = read(&handle, &reads::INBOX, &Args::new());
        assert_eq!(rows.len(), 1);
        let linked = read(&handle, &LINKED, &Args::new().text("id", &rows[0].id));
        assert_eq!(
            linked.contains(&first),
            matches!(remove, "neither" | "card")
        );
        assert_eq!(linked.contains(&second), remove != "card");
        let _ = tapped(&handle, &saved, "status/undo");
        assert!(read(&handle, &reads::INBOX, &Args::new()).is_empty());
    }
}

#[test]
fn a_link_picked_from_the_link_key_is_a_card_and_is_linked_when_the_reminder_is_added() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "capture-link");
    let note = command(
        &handle,
        "note.create",
        json!({ "title": "Lisbon trip", "body": "flights and hotel" }),
        "lisbon",
    )["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    let shown = open(&handle, ROOM);
    let shown = typed(&handle, &shown, 1, "Book flights");
    let shown = tapped(&handle, &shown, "capture/key/link");
    let page = rendered(&shown);
    assert!(page.contains("Book flights @"), "{page}");
    assert!(page.contains("trigger=\"@\""), "{page}");
    let shown = tapped(&handle, &shown, &format!("mention:quick/{note}"));
    let page = rendered(&shown);
    assert!(page.contains("Link · Note"), "{page}");
    assert!(page.contains("Lisbon trip"), "{page}");
    assert!(!page.contains("[[Lisbon trip]]"), "{page}");
    let _ = added(&handle, &shown);
    let row = task(&handle, "Book flights");
    let linked = read(&handle, &LINKED, &Args::new().text("id", &row.id));
    assert_eq!(linked, [note]);
}

#[test]
fn a_link_card_comes_off_with_its_cross_and_is_not_linked() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "capture-unlink");
    let note = command(
        &handle,
        "note.create",
        json!({ "title": "Lisbon trip", "body": "flights and hotel" }),
        "lisbon",
    )["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    let shown = open(&handle, ROOM);
    let shown = typed(&handle, &shown, 1, "Book flights");
    let shown = tapped(&handle, &shown, "capture/key/link");
    let shown = tapped(&handle, &shown, &format!("mention:quick/{note}"));
    let shown = tapped(&handle, &shown, &format!("capture/link/{note}/remove"));
    assert!(!rendered(&shown).contains("Link · Note"));
    let _ = added(&handle, &shown);
    let row = task(&handle, "Book flights");
    assert!(read(&handle, &LINKED, &Args::new().text("id", &row.id)).is_empty());
}

#[test]
fn a_photo_picked_from_the_photo_key_is_a_card_and_is_attached_when_the_reminder_is_added() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "capture-photo");
    let shown = open(&handle, ROOM);
    let shown = typed(&handle, &shown, 1, "Get passport photos");
    let asked = send_all(&handle, shown.instance, tap("capture/key/photo"));
    let effect = asked
        .effects
        .iter()
        .find_map(|effect| match effect.kind.as_ref() {
            Some(wire::shell_effect::Kind::PickPhoto(pick)) => {
                assert!(!pick.multiple);
                Some(effect.effect_id)
            }
            _ => None,
        })
        .expect("the Photo key opens the photo picker");
    let bytes = b"\x89PNG staged";
    let picked = wire::shell_effect_result::Outcome::Picked(wire::ShellPicked {
        items: vec![wire::ShellPickedItem {
            name: "passport.png".to_owned(),
            media_type: "image/png".to_owned(),
            size: bytes.len() as u64,
            stage_handle: Some(stage_bytes(&handle, "image/png", bytes)),
            ..Default::default()
        }],
    });
    let shown = last(send_all(
        &handle,
        shown.instance,
        wire::room_event::Kind::EffectResult(wire::ShellEffectResult {
            effect_id: effect,
            outcome: Some(picked),
        }),
    ));
    let page = rendered(&shown);
    assert!(page.contains("1 photo"), "{page}");
    let _ = added(&handle, &shown);
    let row = task(&handle, "Get passport photos");
    let held = read(&handle, &ATTACHMENTS, &Args::new().text("id", &row.id));
    assert_eq!(held.len(), 1);
    assert_eq!(held[0].kind, "photo");
}

#[test]
fn a_single_undo_after_return_takes_back_the_whole_capture() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "capture-both");
    let note = command(
        &handle,
        "note.create",
        json!({ "title": "Lisbon trip", "body": "flights and hotel" }),
        "lisbon",
    )["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    let shown = open(&handle, ROOM);
    let shown = typed(&handle, &shown, 1, "Plan the trip #travel");
    let shown = tapped(&handle, &shown, "capture/key/date");
    let shown = tapped(&handle, &shown, "capture/key/due:tomorrow");
    let shown = tapped(&handle, &shown, "capture/key/remind");
    let shown = tapped(&handle, &shown, "capture/key/remind:09:00");
    let shown = tapped(&handle, &shown, "capture/key/star");
    let shown = tapped(&handle, &shown, "capture/key/link");
    let shown = tapped(&handle, &shown, &format!("mention:quick/{note}"));
    let asked = send_all(&handle, shown.instance, tap("capture/key/photo"));
    let effect = asked
        .effects
        .iter()
        .find_map(|effect| match effect.kind.as_ref() {
            Some(wire::shell_effect::Kind::PickPhoto(_)) => Some(effect.effect_id),
            _ => None,
        })
        .expect("the Photo key opens the photo picker");
    let bytes = b"\x89PNG both";
    let picked = wire::shell_effect_result::Outcome::Picked(wire::ShellPicked {
        items: vec![wire::ShellPickedItem {
            name: "map.png".to_owned(),
            media_type: "image/png".to_owned(),
            size: bytes.len() as u64,
            stage_handle: Some(stage_bytes(&handle, "image/png", bytes)),
            ..Default::default()
        }],
    });
    let shown = last(send_all(
        &handle,
        shown.instance,
        wire::room_event::Kind::EffectResult(wire::ShellEffectResult {
            effect_id: effect,
            outcome: Some(picked),
        }),
    ));
    let page = rendered(&shown);
    assert!(
        page.contains("Link · Note") && page.contains("1 photo"),
        "{page}"
    );
    let saved = added(&handle, &shown);
    let row = task(&handle, "Plan the trip");
    let alerts = || {
        handle
            .with_vault(|vault| {
                Ok(vault
                    .read(|conn| centraid_vault::alerts::next(conn, "0000", "0000", 5))?
                    .len())
            })
            .expect("the alert index")
    };
    assert_eq!(alerts(), 1);
    let item = Args::new().text("id", &row.id);
    assert!(row.starred_at.is_some());
    assert_eq!(read(&handle, &NOTE_TAGS, &item)[0].title, "travel");
    assert_eq!(read(&handle, &LINKED, &item), std::slice::from_ref(&note));
    let held = read(&handle, &ATTACHMENTS, &item);
    assert_eq!(held.len(), 1);
    assert_eq!(held[0].kind, "photo");
    let undone = tapped(&handle, &saved, "status/undo");
    assert!(crate::room_support::status_of(&undone).is_some_and(|line| !line.refused));
    assert_eq!(alerts(), 0);
    assert!(read(&handle, &reads::INBOX, &Args::new()).is_empty());
    assert!(read(&handle, &ATTACHMENTS, &item).is_empty());
    assert!(read(&handle, &LINKED, &Args::new().text("id", &note)).is_empty());
}

#[test]
fn a_stale_link_names_the_note_and_keeps_the_whole_draft_until_one_corrected_save() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "capture-refusal");
    let note = command(
        &handle,
        "note.create",
        json!({ "title": "", "body": "Lisbon trip\nPrivate second line" }),
        "lisbon",
    )["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    let shown = typed(&handle, &open(&handle, ROOM), 1, "Book flights #travel");
    let shown = last(send(
        &handle,
        &shown,
        text_change("field/capture_notes", 1, "Book two seats"),
    ));
    let shown = tapped(&handle, &shown, "capture/key/star");
    let shown = tapped(&handle, &shown, "capture/key/link");
    let shown = tapped(&handle, &shown, &format!("mention:quick/{note}"));
    assert!(rendered(&shown).contains("Link · Note"));
    command(&handle, "entity.trash", json!({"ids": [note]}), "trash");
    drop(handle);

    let handle = crate::promise_support::bare_phone(dir.path(), "capture-reopened");
    centraid_screens::attach(&handle);
    let mut shown = open(&handle, ROOM);
    for save in ["key/done", "capture/return"] {
        shown = tapped(&handle, &shown, save);
        let line = crate::room_support::status_of(&shown).expect("a refusal");
        assert!(line.refused);
        assert_eq!(line.sentence, "Restore “Lisbon trip” from Trash first.");
        let page = rendered(&shown);
        for kept in [
            "Book flights #travel",
            "Book two seats",
            "Starred",
            "Link · Note",
        ] {
            assert!(page.contains(kept), "{page}");
        }
        assert!(read(&handle, &reads::INBOX, &Args::new()).is_empty());
        assert!(read(&handle, &centraid_domain::apps::notes::TAGS, &Args::new()).is_empty());
    }
    let shown = open(&handle, ROOM);
    let fixed = tapped(&handle, &shown, &format!("capture/link/{note}/remove"));
    let _ = added(&handle, &fixed);
    drop(handle);

    let handle = crate::promise_support::bare_phone(dir.path(), "capture-corrected");
    centraid_screens::attach(&handle);
    let rows = read(&handle, &reads::INBOX, &Args::new());
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].title, "Book flights");
    assert!(rows[0].starred_at.is_some());
    let item = Args::new().text("id", &rows[0].id);
    assert_eq!(read(&handle, &NOTE_TAGS, &item)[0].title, "travel");
    assert_eq!(
        read(&handle, &reads::BY_ID, &item)[0]
            .description
            .as_deref(),
        Some("Book two seats")
    );
    assert!(read(&handle, &LINKED, &item).is_empty());
    assert!(!rendered(&open(&handle, ROOM)).contains("Book two seats"));
}

#[test]
fn a_reminders_tag_field_opens_on_its_page_and_under_more_details_in_edit() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "details-tag");
    let id = command(&handle, "task.add", json!({ "title": "Pay rent" }), "rent")["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    let shown = open(&handle, &format!("reminders/task/{id}"));
    let page = rendered(&shown);
    assert!(page.contains("Add a tag"), "{page}");
    let field = tapped(&handle, &shown, "tag-field/open");
    assert!(rendered(&field).contains("Find or create a tag"));
    assert!(page.contains("#key/edit"), "{page}");
    let shown = open(&handle, &format!("reminders/task/{id}/edit"));
    let shown = expanded(&handle, &shown);
    let shown = tapped(&handle, &shown, "tag-field/open");
    assert!(
        rendered(&shown).contains("Find or create a tag"),
        "{}",
        rendered(&shown)
    );
}

fn expanded(handle: &centraid_core::Handle, shown: &wire::RoomShown) -> wire::RoomShown {
    last(send_all(
        handle,
        shown.instance,
        wire::room_event::Kind::Change(wire::RoomChange {
            selector_id: "field/more".to_owned(),
            seq: 1,
            value: Some(wire::room_change::Value::Flag(true)),
        }),
    ))
}

#[test]
fn opening_more_controls_or_retrying_cannot_authorize_an_older_draft() {
    use crate::room_support::status_of;

    for control in ["subtasks/add", "tag-field/open", "attach/add/file"] {
        let dir = tempfile::tempdir().expect("dir");
        let h = phone(dir.path(), control);
        let created = command(&h, "task.add", json!({"title":"Original"}), "original");
        let id = created["id"].as_str().expect("a reminder");
        let page = open(&h, &format!("reminders/task/{id}"));
        let editor = expanded(&h, &tapped(&h, &page, "key/edit"));
        let draft = last(send(&h, &editor, text_change("field/title", 1, "Draft")));
        command(&h, "task.edit", json!({"id":id,"title":"Newer"}), "outside");
        let response = send(&h, &draft, tap(control));
        let mut refused = response.shown.into_iter().last().unwrap_or(draft);
        for _ in 0..2 {
            refused = tapped(&h, &refused, "form/save");
            assert_eq!(
                read(&h, &reads::BY_ID, &Args::new().text("id", id))[0].title,
                "Newer",
                "{control}"
            );
            assert_eq!(refused.instance, editor.instance);
            assert!(status_of(&refused).is_some_and(|status| status.refused));
            assert!(rendered(&refused).contains("Draft"));
        }
    }
}

#[test]
fn an_immediate_tag_attachment_and_subtask_leave_the_form_save_and_undo_intact() {
    let dir = tempfile::tempdir().expect("dir");
    let h = phone(dir.path(), "more-save");
    let created = command(&h, "task.add", json!({"title":"Original"}), "original");
    let id = created["id"].as_str().expect("a reminder");
    let item = Args::new().text("id", id);
    let page = open(&h, &format!("reminders/task/{id}"));
    let editor = expanded(&h, &tapped(&h, &page, "key/edit"));
    let draft = last(send(&h, &editor, text_change("field/title", 1, "Draft")));
    let opened = tapped(&h, &draft, "tag-field/open");
    let typed_tag = last(send(
        &h,
        &opened,
        text_change("field/tag-field", 1, "Travel"),
    ));
    let tagged = tapped(&h, &typed_tag, "tag-field/close");
    let attached = last(super::photo_info_card::attach(
        &h,
        &tagged,
        "attach/add/file",
        "ticket.pdf",
        "application/pdf",
        b"%PDF-1.4 ticket",
    ));
    let row = tapped(&h, &attached, "subtasks/add");
    let child = added(&h, &typed(&h, &row, 1, "Passport"));
    let saved = tapped(&h, &child, "form/save");
    assert_eq!(read(&h, &reads::BY_ID, &item)[0].title, "Draft");
    assert_eq!(saved.instance, page.instance);
    tapped(&h, &saved, "status/undo");
    assert_eq!(read(&h, &reads::BY_ID, &item)[0].title, "Original");
    assert_eq!(read(&h, &NOTE_TAGS, &item)[0].title, "Travel");
    assert_eq!(read(&h, &ATTACHMENTS, &item)[0].title, "ticket.pdf");
    assert_eq!(
        read(&h, &reads::SUBTASKS, &Args::new().text("task_id", id))[0].title,
        "Passport"
    );
}

#[test]
fn details_reads_the_facts_and_the_editor_saves_the_star_and_two_alerts() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "details-read");
    let id = command(
        &handle,
        "task.add",
        json!({ "title": "Pay rent", "due": "2020-01-03T09:00", "reminders": [1440] }),
        "rent",
    )["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    let page = rendered(&open(&handle, &format!("reminders/task/{id}")));
    for drawn in ["Due", "Repeat", "Alert", "1 day before", "Priority"] {
        assert!(page.contains(drawn), "{drawn}:\n{page}");
    }
    assert!(!page.contains("Second alert"), "{page}");

    let editor = open(&handle, &format!("reminders/task/{id}/edit"));
    let shown = last(send_all(
        &handle,
        editor.instance,
        wire::room_event::Kind::Change(wire::RoomChange {
            selector_id: "field/star".to_owned(),
            seq: 1,
            value: Some(wire::room_change::Value::Flag(true)),
        }),
    ));
    let shown = last(send_all(
        &handle,
        shown.instance,
        wire::room_event::Kind::Change(wire::RoomChange {
            selector_id: "field/alert2/choice".to_owned(),
            seq: 2,
            value: Some(wire::room_change::Value::Option("60".to_owned())),
        }),
    ));
    let question = tapped(&handle, &shown, "form/save");
    assert!(rendered(&question).contains("Save with a past alert?"));
    tapped(&handle, &question, "confirm/no");

    let page = rendered(&open(&handle, &format!("reminders/task/{id}")));
    assert!(page.contains("Second alert"), "{page}");
    assert!(page.contains("starred"), "{page}");
}

#[test]
fn the_date_row_holds_a_day_and_a_time_and_all_day_takes_the_time_away() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "date-row");
    let id = command(
        &handle,
        "task.add",
        json!({ "title": "Pay rent", "due": "2026-11-27T09:00" }),
        "rent",
    )["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    let editor = open(&handle, &format!("reminders/task/{id}/edit"));
    let page = rendered(&editor);
    assert!(
        page.contains(
            "moment #field/due \"Date\" \"Tomorrow · 09:00\" day=\"Tomorrow\" time=\"09:00\""
        ),
        "{page}"
    );
    let all_day = last(send_all(
        &handle,
        editor.instance,
        wire::room_event::Kind::Change(wire::RoomChange {
            selector_id: "field/all_day".to_owned(),
            seq: 1,
            value: Some(wire::room_change::Value::Flag(true)),
        }),
    ));
    let page = rendered(&all_day);
    assert!(
        page.contains("moment #field/due \"Date\" \"Tomorrow\" day=\"Tomorrow\" value"),
        "{page}"
    );
    assert!(
        page.contains("toggle #field/all_day \"All day\" on"),
        "{page}"
    );
}

#[test]
fn the_root_plus_resumes_the_inbox_draft_until_added_or_cleared() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "quick-resume");
    let start = open(&handle, ROOM);
    let words = typed(&handle, &start, 1, "Order paper");
    let note = last(send(
        &handle,
        &words,
        text_change("field/capture_notes", 1, "Size A4"),
    ));
    tapped(&handle, &note, "capture/key/star");
    assert!(read(&handle, &reads::INBOX, &Args::new()).is_empty());
    let resumed = open(&handle, ROOM);
    let page = rendered(&resumed);
    assert!(
        page.contains("Order paper") && page.contains("Size A4"),
        "{page}"
    );
    let saved = added(&handle, &resumed);
    assert!(task(&handle, "Order paper").starred_at.is_some());
    let page = rendered(&saved);
    assert!(!page.contains("text #field/quick \"Order paper"));
    let fresh = open(&handle, ROOM);
    assert!(!rendered(&fresh).contains("text #field/capture_notes \"Size A4"));
    typed(&handle, &fresh, 1, "Pencils");
    let inbox = open(&handle, "reminders/inbox");
    let again = tapped(&handle, &inbox, "key/add");
    assert!(rendered(&again).contains("Pencils"));
    typed(&handle, &again, 1, "");
    assert!(!rendered(&open(&handle, ROOM)).contains("Pencils"));
}

#[test]
fn back_asks_before_throwing_away_quick_words_and_discard_clears_both_routes() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "quick-discard");
    let list = command(
        &handle,
        "container.create",
        json!({"kind":"task_list","title":"Garden"}),
        "garden",
    )["id"]
        .as_str()
        .unwrap()
        .to_owned();
    for route in [
        ROOM,
        "reminders/inbox",
        "reminders/smart/today",
        &format!("reminders/list/{list}"),
    ] {
        open(&handle, "reminders");
        let page = push(&handle, route);
        let entry = if route == ROOM {
            page
        } else {
            tapped(&handle, &page, "key/add")
        };
        let note = last(send(
            &handle,
            &entry,
            text_change("field/capture_notes", 1, "Only a note"),
        ));
        let question = last(send(
            &handle,
            &note,
            wire::room_event::Kind::Dismissed(wire::RoomDismissed {}),
        ));
        assert!(rendered(&question).contains("Discard changes?"), "{route}");
        let kept = tapped(&handle, &question, "confirm/no");
        assert!(rendered(&kept).contains("Only a note"));
        let row = typed(&handle, &kept, 1, "Peonies");
        let question = tapped(&handle, &row, "back");
        assert!(rendered(&question).contains("Discard changes?"), "{route}");
        let gone = tapped(&handle, &question, "confirm/yes");
        assert_eq!(gone.room.as_ref().unwrap().key, "reminders");
        let fresh = push(&handle, ROOM);
        assert!(!rendered(&fresh).contains("Peonies") && !rendered(&fresh).contains("Only a note"));
        let left = tapped(&handle, &fresh, "back");
        assert_eq!(left.room.as_ref().unwrap().key, "reminders");
        let inbox = push(&handle, "reminders/inbox");
        let fresh = rendered(&tapped(&handle, &inbox, "key/add"));
        assert!(!fresh.contains("Peonies") && !fresh.contains("Only a note"));
    }
}

fn detail_fact<'a>(shown: &'a wire::RoomShown, label: &str) -> Option<&'a wire::RoomFact> {
    blocks(shown).iter().find_map(|block| match &block.kind {
        Some(wire::room_block::Kind::Facts(card)) => {
            card.facts.iter().find(|fact| fact.label == label)
        }
        _ => None,
    })
}

fn picker(
    handle: &centraid_core::Handle,
    detail: &wire::RoomShown,
    label: &str,
) -> wire::RoomShown {
    let fact = detail_fact(detail, label).expect("a reminder fact");
    let sheet = tapped(handle, detail, &fact.open_selector_id);
    let room = sheet.room.as_ref().expect("a picker");
    assert_eq!(room.kind(), wire::RoomKind::Sheet);
    assert_eq!(room.header.as_ref().expect("a title").title, label);
    assert!(!rendered(&sheet).contains("#form/"));
    sheet
}

fn choices(shown: &wire::RoomShown) -> Vec<&wire::RoomRow> {
    blocks(shown)
        .iter()
        .filter_map(section)
        .flat_map(|group| &group.blocks)
        .filter_map(|block| match &block.kind {
            Some(wire::room_block::Kind::Row(row)) => Some(row.as_ref()),
            _ => None,
        })
        .collect()
}

fn new_list(handle: &centraid_core::Handle, title: &str) -> String {
    command(
        handle,
        "container.create",
        json!({"kind":"task_list","title":title}),
        title,
    )["id"]
        .as_str()
        .expect("a list id")
        .to_owned()
}

#[test]
fn a_detail_choice_changes_only_that_value_with_one_undo_and_no_write_on_dismissal() {
    use crate::room_support::status_of;
    use centraid_domain::apps::entity::REVISION_HEAD;

    let dir = tempfile::tempdir().expect("dir");
    let h = phone(dir.path(), "detail-choice");
    let home = new_list(&h, "Home");
    let work = new_list(&h, "Work");
    let section = command(
        &h,
        "task_list.section_add",
        json!({"id":home,"title":"Bills"}),
        "section",
    );
    let created = command(
        &h,
        "task.add",
        json!({
            "title":"Pay rent","description":"Standing order","priority":2,"parent_id":home,
            "section_id":section["section_id"],"rule":"FREQ=MONTHLY","due":"2027-02-01T09:00",
            "reminders":[60,1440],"url":"https://example.org/rent"
        }),
        "rent",
    );
    let id = created["id"].as_str().expect("a reminder");
    command(&h, "flag.set", json!({"id":id,"flag":"starred"}), "star");
    let item = Args::new().text("id", id);
    let task = || read(&h, &reads::BY_ID, &item).remove(0);
    let revision = || read(&h, &REVISION_HEAD, &item).remove(0);
    let alerts = || {
        read(&h, &reads::REMINDERS, &Args::new().text("task_id", id))
            .into_iter()
            .map(|alert| alert.offset_min)
            .collect::<Vec<_>>()
    };
    let before = task();
    let leads = alerts();
    let mut detail = open(&h, &format!("reminders/task/{id}"));
    assert_eq!(leads.len(), 2);
    for (label, current, next, displayed) in [
        ("List", home.as_str(), work.as_str(), "Work"),
        ("List", home.as_str(), "inbox", "Inbox"),
        ("Priority", "1", "7", "Low"),
        ("Priority", "1", "5", "Medium"),
        ("Priority", "1", "0", "None"),
    ] {
        let unchanged = revision();
        let original = detail_fact(&detail, label)
            .expect("the value")
            .value
            .clone();
        for event in [
            tap("back"),
            wire::room_event::Kind::Dismissed(wire::RoomDismissed {}),
            tap(&format!("pick/{current}")),
        ] {
            let sheet = picker(&h, &detail, label);
            let selected: Vec<_> = choices(&sheet)
                .into_iter()
                .filter(|row| row.selected)
                .map(|row| &row.selector_id)
                .collect();
            assert_eq!(selected, [&format!("pick/{current}")]);
            let closed = last(send(&h, &sheet, event));
            assert_eq!(closed.instance, detail.instance);
            assert!(status_of(&closed).is_none());
            assert_eq!(task(), before);
            assert_eq!(revision(), unchanged);
            detail = closed;
        }
        let sheet = picker(&h, &detail, label);
        let pick = format!("pick/{next}");
        let updated = tapped(&h, &sheet, &pick);
        assert_eq!(updated.instance, detail.instance);
        assert_eq!(
            status_of(&updated).expect("the Undo").action_selector_id,
            "status/undo"
        );
        assert_eq!(
            detail_fact(&updated, label).expect("the change").value,
            displayed
        );
        assert!(send(&h, &sheet, tap(&pick)).shown.is_empty());
        let mut after = before.clone();
        if label == "List" {
            after.parent_id = (next != "inbox").then(|| next.to_owned());
            after.section_id = None;
        } else {
            after.priority = next.parse().expect("a priority");
        }
        assert_eq!(task(), after);
        assert_eq!(alerts(), leads);
        assert_eq!(revision().count, unchanged.count + 1);
        detail = tapped(&h, &updated, "status/undo");
        assert_eq!(
            detail_fact(&detail, label).expect("the original").value,
            original
        );
        assert_eq!(task(), before);
        assert_eq!(alerts(), leads);
        assert_eq!(revision().count, unchanged.count);
    }
}

#[test]
fn a_choice_opened_before_an_outside_edit_refuses_the_stale_pick() {
    use crate::room_support::status_of;
    let dir = tempfile::tempdir().expect("dir");
    let h = phone(dir.path(), "detail-stale");
    let work = new_list(&h, "Work");
    let created = command(&h, "task.add", json!({"title":"Pack"}), "pack");
    let id = created["id"].as_str().expect("a reminder");
    let task = || read(&h, &reads::BY_ID, &Args::new().text("id", id)).remove(0);
    let mut detail = open(&h, &format!("reminders/task/{id}"));
    assert_eq!(detail_fact(&detail, "List").expect("a list").value, "Inbox");
    for (label, next) in [("List", work.as_str()), ("Priority", "1")] {
        let sheet = picker(&h, &detail, label);
        command(&h, "task.edit", json!({"id":id,"description":label}), label);
        let changed = task();
        let refused = tapped(&h, &sheet, &format!("pick/{next}"));
        let status = status_of(&refused).expect("a refusal");
        assert!(status.refused && status.action_selector_id.is_empty());
        assert_eq!(task(), changed);
        detail = tapped(&h, &refused, "back");
    }
    let sheet = picker(&h, &detail, "List");
    command(&h, "entity.trash", json!({"ids":[work]}), "remove");
    let refused = tapped(&h, &sheet, &format!("pick/{work}"));
    assert!(status_of(&refused).is_some_and(|status| status.refused));
    assert_eq!(task().parent_id, None);
}

#[test]
fn list_and_priority_apply_to_what_the_sheet_first_shows() {
    let dir = tempfile::tempdir().expect("dir");
    let h = phone(dir.path(), "detail-fresh");
    let work = new_list(&h, "Work");
    let created = command(&h, "task.add", json!({"title":"Pack"}), "pack");
    let id = created["id"].as_str().expect("a reminder");
    let mut detail = open(&h, &format!("reminders/task/{id}"));
    for (label, next) in [("List", work.as_str()), ("Priority", "1")] {
        command(&h, "task.edit", json!({"id":id,"description":label}), label);
        let sheet = picker(&h, &detail, label);
        let updated = tapped(&h, &sheet, &format!("pick/{next}"));
        assert_eq!(updated.instance, detail.instance);
        let task = read(&h, &reads::BY_ID, &Args::new().text("id", id)).remove(0);
        assert_eq!(task.description.as_deref(), Some(label));
        assert_eq!(task.parent_id.as_deref(), Some(work.as_str()));
        if label == "Priority" {
            assert_eq!(task.priority, 1);
        }
        assert_eq!(
            detail_fact(&updated, label)
                .expect("a fact")
                .open_selector_id,
            detail_fact(&detail, label)
                .expect("a fact")
                .open_selector_id
        );
        detail = updated;
    }
}

#[test]
fn a_subtask_keeps_its_parent_and_a_trashed_task_cannot_be_picked() {
    let dir = tempfile::tempdir().expect("dir");
    let h = phone(dir.path(), "detail-subtask");
    let parent = command(&h, "task.add", json!({"title":"Pack"}), "pack");
    let created = command(
        &h,
        "task.add",
        json!({"title":"Passport","parent_id":parent["id"]}),
        "passport",
    );
    let id = created["id"].as_str().expect("a reminder");
    let key = format!("reminders/task/{id}");
    let detail = open(&h, &key);
    assert!(detail_fact(&detail, "List").is_none());
    let sheet = picker(&h, &detail, "Priority");
    let updated = tapped(&h, &sheet, "pick/1");
    let child = read(&h, &reads::BY_ID, &Args::new().text("id", id)).remove(0);
    assert_eq!(child.parent_id.as_deref(), parent["id"].as_str());
    assert_eq!(child.priority, 1);
    assert!(detail_fact(&updated, "List").is_none());
    let sheet = picker(&h, &updated, "Priority");
    command(&h, "entity.trash", json!({"ids":[id]}), "trash");
    let refused = tapped(&h, &sheet, "pick/0");
    assert!(crate::room_support::status_of(&refused).is_some_and(|status| status.refused));
    assert!(read(&h, &reads::BY_ID, &Args::new().text("id", id)).is_empty());
    let deleted = open(&h, &key);
    assert!(matches!(
        deleted.room.expect("a page").state,
        Some(wire::room::State::Failed(_))
    ));
}

#[test]
fn the_list_picker_keeps_the_current_destination_checked_once_across_pages() {
    let dir = tempfile::tempdir().expect("dir");
    let h = phone(dir.path(), "detail-paged");
    let mut lists: Vec<_> = (0..reads::LISTS.decl.bound + 2)
        .map(|n| new_list(&h, &format!("List {n}")))
        .collect();
    lists.sort_unstable();
    let current = lists.last().expect("the last list");
    let next = &lists[lists.len() - 2];
    let created = command(
        &h,
        "task.add",
        json!({"title":"Buy milk","parent_id":current}),
        "milk",
    );
    let id = created["id"].as_str().expect("a reminder");
    let detail = open(&h, &format!("reminders/task/{id}"));
    let sheet = picker(&h, &detail, "List");
    let first = choices(&sheet);
    assert_eq!(first.iter().filter(|row| row.selected).count(), 1);
    assert!(
        first
            .iter()
            .any(|row| row.selected && row.selector_id == format!("pick/{current}"))
    );
    assert!(
        !first
            .iter()
            .any(|row| row.selector_id == format!("pick/{next}"))
    );
    let more = blocks(&sheet).iter().find_map(section).expect("choices");
    let page = tapped(&h, &sheet, &more.next_page_selector_id);
    let all = choices(&page);
    assert_eq!(all.len(), lists.len() + 1);
    assert_eq!(all.iter().filter(|row| row.selected).count(), 1);
    let updated = tapped(&h, &page, &format!("pick/{next}"));
    assert_eq!(updated.instance, detail.instance);
    let task = read(&h, &reads::BY_ID, &Args::new().text("id", id)).remove(0);
    assert_eq!(task.parent_id.as_ref(), Some(next));
}

#[test]
fn the_afternoon_bell_only_suggests_future_slots_and_names_tomorrow() {
    use crate::promise_support::{clock, phone_at};
    let dir = tempfile::tempdir().expect("dir");
    let clock = clock();
    clock.advance_ms((4 * 60 + 55) * 60_000);
    let h = phone_at(dir.path(), "future-presets", clock.clone());
    let row = typed(&h, &open(&h, ROOM), 1, "Buy milk");
    let times = tapped(&h, &row, "capture/key/remind");
    let page = rendered(&times);
    assert!(!page.contains("capture/key/remind:09:00"), "{page}");
    assert!(!page.contains("capture/key/remind:13:00"), "{page}");
    assert!(page.contains("capture/key/remind:18:00"), "{page}");
    assert!(page.contains("Tomorrow, 09:00"), "{page}");
    assert!(
        page.contains("Remind me") && !page.contains("Remind me today"),
        "{page}"
    );

    let next = tapped(&h, &times, "capture/key/tomorrow-am");
    assert!(rendered(&next).contains("Tomorrow · Remind at 09:00"));
    let tomorrow = tapped(&h, &next, "capture/key/remind");
    assert!(rendered(&tomorrow).contains("capture/key/remind:09:00"));
    let empty = added(&h, &tomorrow);
    assert_eq!(
        task(&h, "Buy milk").due.as_deref(),
        Some("2026-11-27T09:00")
    );
    clock.advance_ms((3 * 60 + 5) * 60_000);
    let evening = rendered(&tapped(&h, &empty, "capture/key/remind"));
    assert!(!evening.contains("capture/key/remind:"), "{evening}");
    assert!(evening.contains("Tomorrow, 09:00"), "{evening}");
}

#[test]
fn an_explicit_today_replaces_a_restored_drafts_tomorrow_choice() {
    let dir = tempfile::tempdir().expect("dir");
    let h = phone(dir.path(), "quick-replace");
    let row = typed(&h, &open(&h, ROOM), 1, "Lunch");
    let panel = tapped(&h, &row, "capture/key/remind");
    tapped(&h, &panel, "capture/key/tomorrow-am");
    let restored = open(&h, ROOM);
    assert!(rendered(&restored).contains("Tomorrow · Remind at 09:00"));
    let row = typed(&h, &restored, 1, "Study today 9am");
    let page = rendered(&row);
    assert!(
        page.contains("Saved as “Study”. Alert at due time"),
        "{page}"
    );
    let question = tapped(&h, &row, "key/done");
    assert!(rendered(&question).contains("Save with a past alert?"));
    assert!(read(&h, &reads::INBOX, &Args::new()).is_empty());
    tapped(&h, &question, "confirm/no");
    assert_eq!(task(&h, "Study").due.as_deref(), Some("2026-11-26T09:00"));
}

#[test]
fn a_later_picker_wins_until_the_member_types_a_new_day_or_time() {
    let dir = tempfile::tempdir().expect("dir");
    let h = phone(dir.path(), "quick-priority");
    let row = typed(&h, &open(&h, ROOM), 1, "Study today 10am");
    let panel = tapped(&h, &row, "capture/key/remind");
    tapped(&h, &panel, "capture/key/tomorrow-am");
    let row = typed(&h, &open(&h, ROOM), 1, "Study maths today 10am #school");
    assert!(rendered(&row).contains("Tomorrow · Remind at 09:00"));
    let row = typed(&h, &row, 2, "Study maths today 4pm #school");
    let page = rendered(&row);
    assert!(
        page.contains("\"16:00\" x#typed/time/keep")
            && page.contains("Tomorrow · Alert at due time"),
        "{page}"
    );
    assert!(!page.contains("typed/day/keep"), "{page}");
    let row = typed(&h, &row, 3, "Study maths 2026-12-02 4pm #school");
    added(&h, &row);
    assert_eq!(
        task(&h, "Study maths").due.as_deref(),
        Some("2026-12-02T16:00")
    );
}

#[test]
fn time_passing_after_a_preset_was_picked_is_checked_again_at_save() {
    use crate::promise_support::{clock, phone_at};
    let dir = tempfile::tempdir().expect("dir");
    let clock = clock();
    let h = phone_at(dir.path(), "stale-preset", clock.clone());
    let row = typed(&h, &open(&h, ROOM), 1, "Drop off parcel");
    let times = tapped(&h, &row, "capture/key/remind");
    let row = tapped(&h, &times, "capture/key/remind:13:00");
    assert!(rendered(&row).contains("Today · Remind at 13:00"));
    clock.advance_ms(3 * 60 * 60_000);
    let ask = rendered(&added(&h, &row));
    assert!(ask.contains("Save with a past alert?"), "{ask}");
    assert!(read(&h, &reads::INBOX, &Args::new()).is_empty());
}

#[test]
fn a_manual_past_time_has_to_be_confirmed_on_all_three_add_paths() {
    for action in ["key/done", "capture/return", "capture/info"] {
        let dir = tempfile::tempdir().expect("dir");
        let h = phone(dir.path(), "manual-past");
        let row = typed(&h, &open(&h, ROOM), 1, "Call Maya");
        let times = tapped(&h, &row, "capture/key/remind");
        let row = last(send(
            &h,
            &times,
            wire::room_event::Kind::Change(wire::RoomChange {
                selector_id: "field/capture_time".into(),
                seq: 1,
                value: Some(wire::room_change::Value::Moment("09:00".into())),
            }),
        ));
        let question = tapped(&h, &row, action);
        let page = rendered(&question);
        assert!(
            page.contains("26 November 2026") && page.contains("09:00"),
            "{page}"
        );
        assert!(
            page.contains("Change it") && page.contains("Save anyway"),
            "{page}"
        );
        assert!(read(&h, &reads::INBOX, &Args::new()).is_empty());
        let kept = tapped(&h, &question, "confirm/yes");
        assert!(rendered(&kept).contains("Call Maya"));
        assert!(rendered(&kept).contains("Today · Remind at 09:00"));
        let question = tapped(&h, &kept, action);
        tapped(&h, &question, "confirm/no");
        assert_eq!(
            task(&h, "Call Maya").due.as_deref(),
            Some("2026-11-26T09:00")
        );
        assert_eq!(read(&h, &reads::INBOX, &Args::new()).len(), 1);
    }
}

#[test]
fn a_date_only_preview_is_silent_until_a_time_is_added_to_the_typed_day() {
    let dir = tempfile::tempdir().expect("dir");
    let h = phone(dir.path(), "combined-preview");
    let row = typed(&h, &open(&h, ROOM), 1, "Call Nan tomorrow");
    assert!(rendered(&row).contains("Saved as “Call Nan”. No alert"));
    let times = tapped(&h, &row, "capture/key/remind");
    let row = tapped(&h, &times, "capture/key/remind:09:00");
    let text = rendered(&row);
    assert!(
        text.contains("Saved as “Call Nan”. Remind at 09:00"),
        "{text}"
    );
    added(&h, &row);
    let item = task(&h, "Call Nan");
    assert_eq!(item.due.as_deref(), Some("2026-11-27T09:00"));
    let alerts = read(
        &h,
        &reads::REMINDERS,
        &Args::new().text("task_id", &item.id),
    );
    assert_eq!(alerts.len(), 1);
    assert_eq!(alerts[0].offset_min, 0);
}

#[test]
fn the_first_list_can_be_created_from_the_root_or_while_typing() {
    let dir = tempfile::tempdir().expect("dir");
    let h = phone(dir.path(), "first-list");
    let root = open(&h, "reminders");
    assert!(rendered(&root).contains("#lists/add"));
    let form = tapped(&h, &root, "lists/add");
    let form = last(send(&h, &form, text_change("field/title", 1, "Groceries")));
    let root = tapped(&h, &form, "form/save");
    assert!(rendered(&root).contains("Groceries"));
    assert!(read(&h, &reads::INBOX, &Args::new()).is_empty());
    let add = tapped(&h, &root, "key/add");
    let row = typed(&h, &add, 1, "Pick up order tomorrow");
    let lists = tapped(&h, &row, "capture/key/list");
    let form = tapped(&h, &lists, "capture/list/new");
    let kept = tapped(&h, &form, "form/cancel");
    assert!(rendered(&kept).contains("Pick up order tomorrow"));
    let form = tapped(&h, &kept, "capture/list/new");
    let form = last(send(&h, &form, text_change("field/title", 1, "Errands")));
    let row = tapped(&h, &form, "form/save");
    let page = rendered(&row);
    assert!(
        page.contains("Pick up order tomorrow") && page.contains("In Errands"),
        "{page}"
    );
    added(&h, &row);
    let list = read(&h, &reads::LISTS, &Args::new())
        .into_iter()
        .find(|l| l.title == "Errands")
        .expect("saved list");
    let rows = read(&h, &reads::IN_LIST, &Args::new().text("list_id", &list.id));
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].title, "Pick up order");
    assert_eq!(rows[0].due.as_deref(), Some("2026-11-27"));
    assert!(
        read(
            &h,
            &reads::REMINDERS,
            &Args::new().text("task_id", &rows[0].id)
        )
        .is_empty()
    );
}

#[test]
fn a_typed_repeat_makes_a_repeating_reminder_with_one_undo() {
    let dir = tempfile::tempdir().expect("dir");
    let h = phone(dir.path(), "typed-repeat");
    let row = typed(&h, &open(&h, ROOM), 1, "Gym #health every Monday 7am");
    let page = rendered(&row);
    assert!(page.contains("read \"every Monday | 7am\""), "{page}");
    assert!(
        page.contains("\"Every Monday\" x#typed/repeat/keep says=\"Keep “every Monday” as words\"")
            && page.contains("\"07:00\" x#typed/time/keep says=\"Keep “7am” as words\""),
        "{page}"
    );
    assert!(
        page.contains("note=\"Saved as “Gym”. First on Monday 30 November.\""),
        "{page}"
    );
    assert!(page.contains("Also understood: “every weekday”"), "{page}");
    let done = added(&h, &row);
    let gym = task(&h, "Gym");
    assert_eq!(gym.due.as_deref(), Some("2026-11-30T07:00"));
    assert_eq!(gym.rule.as_deref(), Some("FREQ=WEEKLY;BYDAY=MO"));
    tapped(&h, &done, "status/undo");
    assert!(read(&h, &reads::INBOX, &Args::new()).is_empty());
}

#[test]
fn a_chips_cross_keeps_the_words_until_the_line_is_added_or_emptied() {
    let dir = tempfile::tempdir().expect("dir");
    let h = phone(dir.path(), "typed-kept");
    let row = typed(&h, &open(&h, ROOM), 1, "Call the guests every Monday 7am");
    let row = tapped(&h, &row, "typed/repeat/keep");
    let page = rendered(&row);
    assert!(
        page.contains("Saved as “Call the guests every Monday”.") && page.contains("read \"7am\""),
        "{page}"
    );
    let row = typed(&h, &row, 2, "Call all the guests every Monday 8am");
    let page = rendered(&row);
    assert!(
        page.contains("Saved as “Call all the guests every Monday”. Tomorrow · "),
        "the words stay words while the line is typed: {page}"
    );
    let restored = open(&h, ROOM);
    assert!(
        rendered(&restored).contains("Saved as “Call all the guests every Monday”."),
        "{}",
        rendered(&restored)
    );
    let row = typed(&h, &restored, 1, "");
    let row = typed(&h, &row, 2, "Gym every Monday");
    assert!(
        rendered(&row).contains("Saved as “Gym”."),
        "{}",
        rendered(&row)
    );
}

#[test]
fn a_time_typed_alone_is_the_next_time_it_comes() {
    let dir = tempfile::tempdir().expect("dir");
    let h = phone(dir.path(), "typed-time");
    let due = |words: &str, said: &str| {
        let row = typed(&h, &open(&h, ROOM), 1, words);
        let page = rendered(&row);
        assert!(page.contains(said), "{words}: {page}");
        added(&h, &row);
        task(&h, words.split(' ').next().expect("a word"))
            .due
            .expect("a due")
    };
    assert_eq!(due("Run 10:01", "Today · "), "2026-11-26T10:01");
    assert_eq!(due("Rest 10:00", "Tomorrow · "), "2026-11-27T10:00");
    assert_eq!(due("Read 9:59", "Tomorrow · "), "2026-11-27T09:59");
    assert_eq!(due("Pray 12am", "Tomorrow · "), "2026-11-27T00:00");
}
