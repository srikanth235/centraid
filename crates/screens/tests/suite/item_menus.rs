use centraid_api_proto::core_v1 as wire;
use centraid_core::rooms::RoomCtx;
use centraid_vault::commands::locker::field_id_of;
use serde_json::{Value, json};
use wire::room_block::Kind;

use super::promise_support::phone as phone_with_files;
use super::room_support::{add_login, command, first, open, phone, tap, text};

fn made(handle: &centraid_core::handle::Handle, name: &str, input: Value) -> String {
    command(handle, name, input, name)["id"]
        .as_str()
        .expect("id")
        .to_owned()
}

fn menus_in(blocks: &[wire::RoomBlock], out: &mut Vec<(String, wire::RoomMenu)>) {
    for block in blocks {
        match block.kind.as_ref() {
            Some(Kind::Section(section)) => menus_in(&section.blocks, out),
            Some(Kind::Row(row)) => {
                if let Some(menu) = &row.menu {
                    out.push((row.selector_id.clone(), menu.clone()));
                }
            }
            _ => {}
        }
    }
}

fn row_menu(shown: &wire::RoomShown, id: &str) -> wire::RoomMenu {
    let Some(wire::room::State::Ready(ready)) = &shown.room.as_ref().expect("room").state else {
        panic!("not ready: {}", text(shown));
    };
    let mut menus = Vec::new();
    menus_in(&ready.blocks, &mut menus);
    menus
        .into_iter()
        .find(|(row, _)| row.contains(id))
        .unwrap_or_else(|| panic!("no row for {id}: {}", text(shown)))
        .1
}

fn page_menu(shown: &wire::RoomShown) -> wire::RoomMenu {
    let header = shown.room.as_ref().and_then(|room| room.header.as_ref());
    header
        .expect("header")
        .keys
        .iter()
        .find_map(|key| key.menu.clone())
        .unwrap_or_else(|| panic!("no menu: {}", text(shown)))
}

fn labels(menu: &wire::RoomMenu) -> Vec<String> {
    menu.sections
        .iter()
        .flat_map(|section| &section.items)
        .map(|item| item.label.clone())
        .collect()
}

fn well_formed(what: &str, menu: &wire::RoomMenu) {
    let labels = labels(menu);
    assert!(!menu.sheet, "{what}: a small menu, not a sheet");
    for item in menu.sections.iter().flat_map(|section| &section.items) {
        assert!(!item.icon.is_empty(), "{what}: {} has no icon", item.label);
    }
    let [first, last] = menu.sections.as_slice() else {
        panic!("{what}: Move to trash stands apart: {labels:?}");
    };
    assert_eq!(last.items.len(), 1, "{what}: {labels:?}");
    assert!(last.items[0].destructive, "{what}: {labels:?}");
    assert_eq!(last.items[0].label, "Move to trash", "{what}");
    assert!(first.items.iter().all(|item| !item.destructive), "{what}");
    let shared: Vec<usize> = ["Share", "Star", "Tag", "Link to…", "Move to…"]
        .iter()
        .filter_map(|name| labels.iter().position(|label| label == name))
        .collect();
    assert_eq!(
        shared,
        (0..shared.len()).collect::<Vec<_>>(),
        "{what}: {labels:?}"
    );
    let own = labels
        .iter()
        .position(|label| label == "History")
        .unwrap_or_else(|| panic!("{what}: {labels:?}"));
    let after: Vec<&str> = labels[own + 1..].iter().map(String::as_str).collect();
    assert!(
        after == ["Move to trash"] || after == ["Select", "Move to trash"],
        "{what}: {labels:?}"
    );
}

#[test]
fn a_thing_has_one_menu_on_its_row_and_on_its_page() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone_with_files(dir.path(), "item-menus");
    let note = made(
        &handle,
        "note.create",
        json!({ "title": "Packing", "body": "Boots" }),
    );
    let doc = made(&handle, "document.create_text", json!({ "title": "Lease" }));
    let person = made(&handle, "person.add", json!({ "title": "Ana Diaz" }));
    let list = made(
        &handle,
        "container.create",
        json!({ "kind": "task_list", "title": "Home" }),
    );
    let task = made(
        &handle,
        "task.add",
        json!({ "title": "Pay the bill", "due": "2026-11-27", "parent_id": list }),
    );
    let account = made(
        &handle,
        "account.add",
        json!({ "title": "Checking", "type": "checking", "currency": "USD" }),
    );
    let txn = made(
        &handle,
        "txn.add",
        json!({ "account_id": account, "posted_on": "2026-11-24", "amount_minor": -500, "title": "Coffee" }),
    );
    let workout = made(
        &handle,
        "workout.log",
        json!({ "title": "Morning run", "starts": "2026-11-24T07:00:00.000Z", "type": "Run" }),
    );
    let mut wrong = Vec::new();
    for (list, id, page) in [
        ("notes".to_owned(), &note, format!("notes/note/{note}")),
        ("docs/folders".to_owned(), &doc, format!("docs/doc/{doc}")),
        ("people".to_owned(), &person, format!("person/{person}")),
        (
            format!("reminders/list/{list}"),
            &task,
            format!("reminders/task/{task}"),
        ),
        ("money".to_owned(), &txn, format!("money/txn/{txn}")),
        (
            "health/workouts".to_owned(),
            &workout,
            format!("health/workout/{workout}"),
        ),
    ] {
        let row = row_menu(&open(&handle, &list, true), id);
        let detail = page_menu(&open(&handle, &page, false));
        well_formed(&format!("{list} row"), &row);
        well_formed(&page, &detail);
        assert_eq!(
            labels(&detail)[..4],
            ["Share", "Star", "Tag", "Link to…"],
            "{page}"
        );
        let mut on_row = labels(&row);
        on_row.retain(|label| label != "Select");
        if on_row != labels(&detail) {
            wrong.push((page, on_row, labels(&detail)));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn an_event_has_one_menu_in_the_list_and_on_its_page() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "event-menus");
    let event = made(
        &handle,
        "event.propose",
        json!({ "title": "Dentist", "starts": "2026-11-27T09:00", "ends": "2026-11-27T10:00", "timing": "floating" }),
    );
    let day = open(&handle, "calendar", true);
    let list = first(tap(&handle, day.instance, "key/view/menu/list"));
    let row = row_menu(&list, &event);
    let detail = page_menu(&open(&handle, &format!("calendar/event/{event}"), false));
    well_formed("list", &row);
    well_formed("page", &detail);
    let mut on_row = labels(&row);
    on_row.retain(|label| label != "Select");
    assert_eq!(on_row, labels(&detail));
}

#[test]
fn a_locker_item_offers_neither_a_tag_nor_a_link_nor_a_share() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "locker-menus");
    handle.locker_unlock().expect("unlock to seed");
    let item = "019a1111-1111-7111-8111-111111111111";
    let field = field_id_of(item, "password");
    add_login(&handle, item, "Bank", &field, "test-secret");
    let tiles = open(&handle, "locker", true);
    let all = first(tap(&handle, tiles.instance, "tile/all"));
    let row = row_menu(&all, item);
    let detail = page_menu(&open(&handle, &format!("locker/item/{item}"), false));
    for (what, menu) in [("row", &row), ("page", &detail)] {
        well_formed(what, menu);
        for leak in ["Share", "Tag", "Link to…"] {
            assert!(!labels(menu).contains(&leak.to_owned()), "{what}: {leak}");
        }
    }
}

#[test]
fn a_thing_is_shared_from_its_row_as_from_its_page() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "row-share");
    let note = made(
        &handle,
        "note.create",
        json!({ "title": "Packing", "body": "Boots" }),
    );
    let shared = |shown: &wire::RoomShown, menu: &wire::RoomMenu| {
        let item = menu.sections[0].items[0].selector_id.clone();
        let answer = tap(&handle, shown.instance, &item);
        answer
            .effects
            .iter()
            .find_map(|effect| match effect.kind.as_ref() {
                Some(wire::shell_effect::Kind::Share(share)) => Some(share.clone()),
                _ => None,
            })
            .expect("the share sheet")
    };
    let list = open(&handle, "notes", true);
    let from_row = shared(&list, &row_menu(&list, &note));
    let page = open(&handle, &format!("notes/note/{note}"), false);
    let from_page = shared(&page, &page_menu(&page));
    assert_eq!(from_row, from_page);
    assert!(from_row.items[0].text.contains("Boots"), "{from_row:?}");
}
