use centraid_api_proto::core_v1 as wire;
use centraid_core::handle::Handle;
use centraid_core::rooms::RoomCtx as _;
use centraid_vault::commands::locker::field_id_of;
use serde_json::json;
use wire::room_block::Kind;

use super::room_support::{
    add_login, cancelled, command, first, open, owner_answer, owner_prompt, passed, phone, tap,
    text,
};

fn id(n: u8) -> String {
    format!("019a1111-1111-7111-8111-1111111111{n:02}")
}

fn add(handle: &Handle, n: u8, item_type: &str, title: &str) {
    command(
        handle,
        "locker.add_item",
        json!({ "item_id": id(n), "type": item_type, "title": title, "fields": [] }),
        &format!("add-{n}"),
    );
}

fn sections(shown: &wire::RoomShown) -> Vec<(String, Vec<String>)> {
    let Some(wire::room::State::Ready(ready)) = &shown.room.as_ref().expect("room").state else {
        panic!("not ready: {}", text(shown));
    };
    ready
        .blocks
        .iter()
        .filter_map(|block| match &block.kind {
            Some(Kind::Section(section)) => Some((
                section.heading.clone(),
                section
                    .blocks
                    .iter()
                    .filter_map(|block| match &block.kind {
                        Some(Kind::Row(row)) => Some(row.title.clone()),
                        _ => None,
                    })
                    .collect(),
            )),
            _ => None,
        })
        .collect()
}

fn opened(answer: &wire::RoomResponse) -> String {
    first(answer.clone()).room.expect("room").key
}

#[test]
fn the_first_page_lists_every_item_by_name() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "locker-by-name");
    handle.locker_unlock().expect("unlock to seed");
    add(&handle, 1, "note", "zebra crossing");
    add(&handle, 2, "card", "Mango card");
    add(&handle, 3, "wifi", "apartment");
    command(
        &handle,
        "flag.set",
        json!({ "id": id(2), "flag": "starred" }),
        "star",
    );

    let page = open(&handle, "locker", true);
    assert_eq!(
        sections(&page),
        [
            ("Starred".to_owned(), vec!["Mango card".to_owned()]),
            (
                "Items".to_owned(),
                vec![
                    "apartment".to_owned(),
                    "Mango card".to_owned(),
                    "zebra crossing".to_owned()
                ]
            ),
        ]
    );
    assert!(!text(&page).contains("Secrets stay hidden"));
}

#[test]
fn a_tile_opens_a_page_of_its_own_that_says_when_it_holds_nothing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "locker-tile-page");
    handle.locker_unlock().expect("unlock to seed");
    add(&handle, 1, "card", "Visa");
    add(&handle, 2, "note", "Diary");

    let page = open(&handle, "locker", true);
    let cards = tap(&handle, page.instance, "tile/cards");
    assert_eq!(opened(&cards), "locker/type/card");
    let cards = first(cards);
    let room = cards.room.as_ref().expect("room");
    let header = room.header.as_ref().expect("header");
    assert_eq!(
        (
            header.title.as_str(),
            header.back.as_ref().expect("back").label.as_str()
        ),
        ("Cards", "Locker")
    );
    assert!(room.secure);
    assert_eq!(sections(&cards), [(String::new(), vec!["Visa".to_owned()])]);

    let page = open(&handle, "locker", true);
    let wifi = first(tap(&handle, page.instance, "tile/wifi"));
    let said = text(&wifi);
    assert!(said.contains("No Wi\u{2011}Fi networks yet."), "{said}");
    assert!(!said.contains("Keep a password"), "{said}");
    let form = first(tap(&handle, wifi.instance, "empty/add"));
    let said = text(&form);
    assert!(
        said.contains("Network") && !said.contains("Username"),
        "{said}"
    );
}

#[test]
fn codes_lists_only_the_items_that_keep_one() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "locker-codes-page");
    handle.locker_unlock().expect("unlock to seed");
    add_login(
        &handle,
        &id(1),
        "Bank",
        &field_id_of(&id(1), "password"),
        "made-up",
    );
    let (sealed, key_id) = handle
        .locker_seal_field(&field_id_of(&id(2), "otp_seed"), "GEZDGNBVGY3TQOJQ")
        .expect("seal");
    command(
        &handle,
        "locker.add_item",
        json!({
            "item_id": id(2), "type": "login", "title": "Forge",
            "fields": [{ "field_id": field_id_of(&id(2), "otp_seed"), "field_key": "otp_seed",
                         "value": sealed, "key_id": key_id }],
        }),
        "forge",
    );
    let codes = open(&handle, "locker/type/codes", false);
    assert_eq!(
        sections(&codes),
        [(String::new(), vec!["Forge".to_owned()])]
    );
}

#[test]
fn shared_passwords_page_past_the_first_five_hundred_locker_items() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "locker-shared-pages");
    handle.locker_unlock().expect("unlock to seed");
    for n in 0..500 {
        command(
            &handle,
            "locker.add_item",
            json!({
                "item_id": format!("019a1111-1111-7111-8111-{n:012}"),
                "type": "note",
                "title": format!("A {n:03}"),
                "fields": []
            }),
            &format!("note-{n}"),
        );
    }
    let names: Vec<_> = (1..=52).map(|n| format!("Z {n:02}")).collect();
    for n in 1..=52 {
        add_login(
            &handle,
            &id(n),
            &names[usize::from(n - 1)],
            &field_id_of(&id(n), "password"),
            "synthetic",
        );
    }
    assert_eq!(
        handle.locker_shared_password_items().expect("shared").len(),
        names.len(),
    );
    let page = open(&handle, "locker/type/shared", true);
    assert_eq!(sections(&page), [(String::new(), names[..50].to_vec())]);
    let next = super::paging::next_page(&page).expect("two more");
    let all = first(tap(&handle, page.instance, &next));
    assert_eq!(sections(&all), [(String::new(), names)]);
    assert!(super::paging::next_page(&all).is_none());
}

#[test]
fn a_more_row_on_the_wall_unlocks_first_and_then_goes_there() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "locker-then-there");
    for (row, key) in [
        ("more/alerts", "locker/alerts"),
        ("more/trash", "locker/trash"),
    ] {
        let wall = open(&handle, "locker", true);
        let asked = tap(&handle, wall.instance, row);
        let prompt = owner_prompt(&asked).expect("the owner check comes first");
        assert!(!handle.locker_unlocked());
        let answer = owner_answer(&handle, wall.instance, prompt, passed());
        assert_eq!(opened(&answer), key);

        handle.locker_lock().expect("lock");
        let wall = open(&handle, "locker", true);
        let asked = tap(&handle, wall.instance, row);
        let prompt = owner_prompt(&asked).expect("asked again");
        owner_answer(&handle, wall.instance, prompt, cancelled());
        let asked = tap(&handle, wall.instance, "wall/unlock");
        let prompt = owner_prompt(&asked).expect("unlock");
        let answer = owner_answer(&handle, wall.instance, prompt, passed());
        assert_eq!(opened(&answer), "locker", "a cancelled row is forgotten");
        handle.locker_lock().expect("lock");
    }
}

#[test]
fn a_starred_pick_beyond_the_first_page_stays_visible_and_is_not_counted_twice() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "locker-star-selection");
    handle.locker_unlock().expect("unlock");
    for n in 1..=51 {
        add(&handle, n, "note", &format!("Note {n:02}"));
    }
    for n in [1, 51] {
        command(
            &handle,
            "flag.set",
            json!({ "id":id(n), "flag":"starred" }),
            &format!("star-{n}"),
        );
    }
    let count = |page: &wire::RoomShown| {
        page.room
            .as_ref()
            .and_then(|room| room.selection.as_ref())
            .expect("selecting")
            .count
    };
    for n in [51, 1] {
        let root = open(&handle, "locker", true);
        let pick = first(tap(
            &handle,
            root.instance,
            &format!("starred/{}/menu/select", id(n)),
        ));
        assert_eq!(count(&pick), 1);
        let occurrences = |page: &wire::RoomShown| {
            sections(page)
                .into_iter()
                .flat_map(|(_, rows)| rows)
                .filter(|title| title == &format!("Note {n:02}"))
                .count()
        };
        assert_eq!(occurrences(&pick), 1);
        let next = first(tap(&handle, root.instance, "section/items/next"));
        assert_eq!(count(&next), 1);
        assert_eq!(occurrences(&next), 1);
        let unpick = first(tap(&handle, root.instance, &format!("row/{}", id(n))));
        assert_eq!(count(&unpick), 0);
        let all = first(tap(&handle, root.instance, "selection/all"));
        assert_eq!(count(&all), 51);
    }
}
