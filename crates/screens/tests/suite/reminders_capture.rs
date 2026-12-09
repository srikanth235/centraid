//! The Reminders quick-add row against board ListQuickStaged: the bar of keys floats above the
//! keyboard, the typed date is worded as a due row is, and a staged photo reads "1 photo".

use centraid_api_proto::core_v1 as wire;

use serde_json::json;

use crate::promise_support::{
    command, last, open, phone, push, rendered, send, send_all, stage_bytes, tap, text_change,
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
    let row = sections
        .iter()
        .find(|s| s.selector_id.ends_with("section/capture"))
        .expect("the capture row");
    assert!(
        row.blocks.iter().all(|block| section(block).is_none()),
        "no section nested in the row, where a shell would not pin it"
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
    let shown = push(&handle, &format!("reminders/task/{task}"));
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
        page.contains("note=\"Tomorrow, 10:00 · understood from “tomorrow 10am”\""),
        "{page}"
    );
    assert!(
        page.contains("pill \"Date\" sym=\"Calendar\" primary"),
        "{page}"
    );
    let shown = typed(&handle, &shown, 2, "Get passport photos 2026-12-01");
    assert!(
        rendered(&shown).contains("Review before adding · due Tue 1 December"),
        "{}",
        rendered(&shown)
    );
}

#[test]
fn a_staged_photo_reads_one_photo_not_its_file_name() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "capture-photo");
    let shown = open(&handle, ROOM);
    let asked = send(&handle, &shown, tap("capture/key/photo"));
    let effect_id = asked
        .effects
        .first()
        .expect("the picker is asked for")
        .effect_id;
    let staged = stage_bytes(&handle, "image/png", b"not really a png");
    let picked = wire::ShellPicked {
        items: vec![wire::ShellPickedItem {
            name: "IMG_0042.png".to_owned(),
            media_type: "image/png".to_owned(),
            size: staged.byte_size,
            stage_handle: Some(staged),
            ..Default::default()
        }],
    };
    let shown = last(send_all(
        &handle,
        shown.instance,
        wire::room_event::Kind::EffectResult(wire::ShellEffectResult {
            effect_id,
            outcome: Some(wire::shell_effect_result::Outcome::Picked(picked)),
        }),
    ));
    let page = rendered(&shown);
    assert!(!page.contains("IMG_0042"), "{page}");
    assert!(page.contains("\"1 photo\""), "{page}");
    assert!(page.contains("\"Photo\""), "{page}");
    assert!(
        page.contains("pill \"Photo\" sym=\"Image\" primary"),
        "{page}"
    );
}
