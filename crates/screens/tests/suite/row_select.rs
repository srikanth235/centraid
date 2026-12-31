use centraid_api_proto::core_v1 as wire;
use serde_json::json;

use crate::promise_support::{command, last, open, phone, push, rendered, send, tap};

pub(super) fn select_all_label(shown: &wire::RoomShown) -> &str {
    shown
        .room
        .as_ref()
        .expect("a room")
        .header
        .as_ref()
        .expect("a header")
        .keys
        .iter()
        .filter_map(|key| key.menu.as_ref())
        .flat_map(|menu| &menu.sections)
        .flat_map(|section| &section.items)
        .find(|item| item.selector_id == "selection/all" && item.enabled)
        .expect("an enabled Select all action")
        .label
        .as_str()
}

#[test]
fn a_row_menus_select_picks_that_row_on_every_list_page() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "row-select");
    let id_of = |name: &str, input, key: &str| {
        command(&handle, name, input, key)["id"]
            .as_str()
            .expect("an id")
            .to_owned()
    };
    let notebook = id_of(
        "container.add",
        json!({ "kind": "notebook", "title": "Trips" }),
        "notebook",
    );
    let folder = id_of(
        "container.add",
        json!({ "kind": "folder", "title": "Papers" }),
        "folder",
    );
    let note = id_of(
        "note.add",
        json!({ "title": "Packing", "body": "Boots", "notebook_id": notebook }),
        "note",
    );
    let entry = id_of(
        "note.add",
        json!({ "title": "", "body": "Rain", "journal_on": "2026-11-26", "mood": "calm" }),
        "entry",
    );
    let lease = id_of(
        "document.create_text",
        json!({ "title": "Lease", "folder_id": folder }),
        "lease",
    );
    let loose = id_of("document.create_text", json!({ "title": "Deed" }), "loose");
    let account = id_of(
        "account.add",
        json!({ "title": "Checking", "type": "checking", "currency": "USD" }),
        "account",
    );
    let txn = id_of(
        "transaction.add",
        json!({ "account_id": account, "posted_on": "2026-11-24", "amount": "84.50", "flow": "out", "title": "Market Fresh" }),
        "txn",
    );
    let task = id_of("task.add", json!({ "title": "Pay rent" }), "task");
    let person = id_of("person.add", json!({ "title": "Ana" }), "person");
    let workout = id_of(
        "workout.log",
        json!({ "type": "run", "starts": "2026-11-26T07:00:00Z", "moving_s": 1800 }),
        "workout",
    );
    for (page, row) in [
        ("reminders/inbox".to_owned(), format!("inbox-task/{task}")),
        ("people".to_owned(), format!("row/{person}")),
        ("health/workouts".to_owned(), format!("row/{workout}")),
        (format!("notes/notebook/{notebook}"), format!("note/{note}")),
        ("notes/journal".to_owned(), format!("journal/{entry}")),
        (format!("docs/folder/{folder}"), format!("doc/{lease}")),
        ("docs/folders".to_owned(), format!("doc/{loose}")),
        ("docs".to_owned(), format!("doc/{lease}")),
        ("money".to_owned(), format!("row/{txn}")),
    ] {
        open(&handle, "home");
        let shown = push(&handle, &page);
        let select = format!("{row}/menu/select");
        assert!(rendered(&shown).contains(&select), "{}", rendered(&shown));
        let sent = send(&handle, &shown, tap(&select));
        assert!(!sent.shown.is_empty(), "{page}: {sent:?}");
        let shown = last(sent);
        let bar = shown
            .room
            .as_ref()
            .and_then(|room| room.selection.clone())
            .expect("a selection bar");
        assert!(bar.on, "{page}");
        assert_eq!(bar.count, 1, "{page}");
        let (ticked, empty) = circles(&shown);
        assert_eq!(ticked, 1, "{page}");
        assert_eq!(title(&shown), "1 selected", "{page}");
        assert!(
            bar.actions
                .iter()
                .any(|item| item.selector_id == "selection/trash" && item.enabled),
            "{page}"
        );
        let shown = last(send(&handle, &shown, tap(&row)));
        assert_eq!(title(&shown), "Select items", "{page}");
        assert_eq!(circles(&shown), (0, ticked + empty), "{page}");
        let room = shown.room.as_ref().expect("a room");
        let actions = &room.selection.as_ref().expect("a bar").actions;
        assert!(actions.len() > 1, "{page}: the keys stay, grey");
        assert!(
            actions
                .iter()
                .all(|item| !item.enabled && !item.icon.is_empty()),
            "{page}"
        );
        let header = room.header.as_ref().expect("a header");
        assert!(
            header.filter.is_none() && header.subtitle.is_empty(),
            "{page}"
        );
        assert_eq!(
            header
                .keys
                .iter()
                .map(|key| (key.label.as_str(), key.role()))
                .collect::<Vec<_>>(),
            [
                ("More", wire::RoomKeyRole::Menu),
                ("Done", wire::RoomKeyRole::Word)
            ],
            "{page}"
        );
        assert!(only_circles(blocks(&shown)), "{page}: {}", rendered(&shown));
        let shown = last(send(&handle, &shown, tap("selection/done")));
        assert_eq!(circles(&shown), (0, 0), "{page}");
    }
}

fn blocks(shown: &wire::RoomShown) -> &[wire::RoomBlock] {
    match shown.room.as_ref().and_then(|room| room.state.as_ref()) {
        Some(wire::room::State::Ready(ready)) => &ready.blocks,
        _ => &[],
    }
}

fn title(shown: &wire::RoomShown) -> &str {
    shown
        .room
        .as_ref()
        .and_then(|room| room.header.as_ref())
        .map_or("", |header| header.title.as_str())
}

fn only_circles(blocks: &[wire::RoomBlock]) -> bool {
    use wire::room_block::Kind;
    blocks.iter().all(|block| match block.kind.as_ref() {
        Some(Kind::Row(row)) => row.picking,
        Some(Kind::DocCards(cards)) => cards.cards.iter().all(|card| card.picking),
        Some(Kind::Section(section)) => only_circles(&section.blocks),
        _ => false,
    })
}

fn circles(shown: &wire::RoomShown) -> (usize, usize) {
    fn count(blocks: &[wire::RoomBlock], out: &mut (usize, usize)) {
        use wire::room_block::Kind;
        for block in blocks {
            match block.kind.as_ref() {
                Some(Kind::Row(row)) if row.picking => tally(row.selected, out),
                Some(Kind::DocCards(cards)) => {
                    for card in cards.cards.iter().filter(|card| card.picking) {
                        tally(card.selected, out);
                    }
                }
                Some(Kind::Section(section)) => count(&section.blocks, out),
                _ => {}
            }
        }
    }
    fn tally(on: bool, out: &mut (usize, usize)) {
        if on { out.0 += 1 } else { out.1 += 1 }
    }
    let mut out = (0, 0);
    count(blocks(shown), &mut out);
    out
}
