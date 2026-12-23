//! One picker links an item to a person (and a Locker item to an account, a place or a person):
//! a tap adds the link, a tap on one already linked takes it off, and the search narrows the list.

use centraid_api_proto::core_v1 as wire;
use centraid_core::rooms::RoomCtx as _;
use centraid_domain::apps::entity as entity_reads;
use centraid_domain::read::Args;
use centraid_vault::commands::locker::field_id_of;
use serde_json::json;

use super::room_support::{
    add_login, change_text, command, first, open, passed, phone, reader, tap, text, unlock_wall,
};

const DOC: &str = "01900000-0000-7000-8000-000000000501";
const ITEM: &str = "019a1111-1111-7111-8111-111111111112";

fn person(handle: &centraid_core::Handle, title: &str) -> String {
    command(
        handle,
        "person.add",
        json!({ "title": title }),
        &format!("add-{title}"),
    )["id"]
        .as_str()
        .expect("the new person's id")
        .to_owned()
}

fn people_on(handle: &centraid_core::Handle, id: &str, rel: &str) -> Vec<String> {
    reader(handle)
        .run(
            &entity_reads::PEOPLE_ON,
            &Args::new().text("id", id).text("rel", rel),
        )
        .expect("people on")
        .rows
        .into_iter()
        .map(|(person, _)| person)
        .collect()
}

#[test]
fn the_person_picker_searches_adds_and_takes_a_link_off_with_one_tap() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "person-picker");
    handle
        .open_own_bytes(dir.path().join("vault.bytes"))
        .expect("the byte store opens");
    command(
        &handle,
        "document.create_text",
        json!({ "id": DOC, "title": "Lease", "body_text": "Terms.", "media_type": "text/plain" }),
        "create-doc",
    );
    let maya = person(&handle, "Maya");
    let ravi = person(&handle, "Ravi");
    let route = format!("person-link/about/{DOC}");

    let picker = open(&handle, &route, false);
    let drawn = text(&picker);
    assert!(
        drawn.contains("Search people") && drawn.contains("Maya") && drawn.contains("Ravi"),
        "{drawn}"
    );
    let field = picker
        .room
        .as_ref()
        .and_then(|room| match &room.state {
            Some(wire::room::State::Ready(ready)) => ready.blocks.first(),
            _ => None,
        })
        .and_then(|block| match &block.kind {
            Some(wire::room_block::Kind::Form(form)) => Some(form),
            _ => None,
        })
        .expect("the search form");
    assert!(field.save.is_none(), "{drawn}");
    let search = &field.fields[0];
    assert_eq!(
        search.label, "",
        "the placeholder is the only words: {drawn}"
    );
    assert_eq!(search.hint, "Search people");
    assert!(
        matches!(&search.input, Some(wire::room_field::Input::Text(text)) if text.kind() == wire::RoomTextKind::Search)
    );
    assert!(!drawn.contains("selected"), "nobody is linked yet: {drawn}");

    let narrowed = first(change_text(
        &handle,
        picker.instance,
        "field/picker_query",
        "Rav",
    ));
    let drawn = text(&narrowed);
    assert!(
        drawn.contains("Ravi") && !drawn.contains("Maya"),
        "the search narrows the list: {drawn}"
    );

    let picker = open(&handle, &route, false);
    tap(&handle, picker.instance, &format!("pick/{maya}"));
    assert_eq!(people_on(&handle, DOC, "about"), vec![maya.clone()]);

    let picker = open(&handle, &route, false);
    let drawn = text(&picker);
    assert!(
        drawn.contains("selected"),
        "a person already linked wears a mark: {drawn}"
    );
    tap(&handle, picker.instance, &format!("pick/{maya}"));
    assert!(
        people_on(&handle, DOC, "about").is_empty(),
        "a tap on a linked person takes the link off"
    );
    assert!(!people_on(&handle, DOC, "about").contains(&ravi));
}

#[test]
fn a_locker_item_is_linked_by_hand_to_an_account_a_place_or_a_person() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "locker-picker");
    handle.locker_unlock().expect("unlock to seed");
    add_login(
        &handle,
        ITEM,
        "Amex login",
        &field_id_of(ITEM, "password"),
        "never-render-this-secret",
    );
    handle.locker_lock().expect("lock");
    let priya = person(&handle, "Priya");
    let home = command(&handle, "place.add", json!({ "title": "Home" }), "add-home")["id"]
        .as_str()
        .expect("the new place's id")
        .to_owned();

    let wall = open(&handle, "locker", true);
    unlock_wall(&handle, &wall, passed());
    let detail = open(&handle, &format!("locker/item/{ITEM}"), false);
    let drawn = text(&detail);
    assert!(
        drawn.contains("section #section/linked \"Linked\"") && drawn.contains("Link to…"),
        "{drawn}"
    );

    let route = format!("person-link/linked/{ITEM}");
    let picker = open(&handle, &route, false);
    let drawn = text(&picker);
    assert!(
        drawn.contains("Priya") && drawn.contains("Home") && drawn.contains("Link to"),
        "{drawn}"
    );
    tap(&handle, picker.instance, &format!("pick/{priya}"));
    let picker = open(&handle, &route, false);
    tap(&handle, picker.instance, &format!("pick/{home}"));

    let linked = reader(&handle)
        .run(&entity_reads::LINKED, &Args::new().text("id", ITEM))
        .expect("linked")
        .rows;
    assert!(
        linked.contains(&priya) && linked.contains(&home),
        "{linked:?}"
    );

    let picker = open(&handle, &route, false);
    tap(&handle, picker.instance, &format!("pick/{priya}"));
    let linked = reader(&handle)
        .run(&entity_reads::LINKED, &Args::new().text("id", ITEM))
        .expect("linked")
        .rows;
    assert!(
        !linked.contains(&priya) && linked.contains(&home),
        "a tap on a linked row takes it off: {linked:?}"
    );
}

#[test]
fn not_them_lasts_only_until_the_transaction_page_is_opened_again() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "not-them");
    person(&handle, "Priya R");
    let account = command(
        &handle,
        "account.add",
        json!({ "title": "Amex", "type": "checking", "currency": "INR" }),
        "add-account",
    )["id"]
        .as_str()
        .expect("the account id")
        .to_owned();
    let txn = command(
        &handle,
        "txn.add",
        json!({ "account_id": account, "posted_on": "2026-11-04", "amount_minor": -120_000, "title": "UPI PRIYA R 4412" }),
        "add-txn",
    )["id"]
        .as_str()
        .expect("the transaction id")
        .to_owned();
    let route = format!("money/txn/{txn}");

    let page = open(&handle, &route, false);
    assert!(
        text(&page).contains("With Priya?"),
        "the payee's name is proposed: {}",
        text(&page)
    );
    let refused = first(tap(&handle, page.instance, "with/not-them"));
    assert!(
        !text(&refused).contains("With Priya?"),
        "Not them hides the proposal on this page: {}",
        text(&refused)
    );

    let again = open(&handle, &route, false);
    assert!(
        text(&again).contains("With Priya?"),
        "opened again, the page proposes again: {}",
        text(&again)
    );
}

#[test]
fn an_empty_touch_tab_keeps_its_filter_key_beside_add() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "touch-empty");
    let drawn = text(&open(&handle, "people/touch", true));
    assert!(
        drawn.contains("filter clear=#filter/clear") && drawn.contains("Add person"),
        "{drawn}"
    );
}

#[test]
fn what_is_about_a_person_is_listed_from_a_folder_too_and_opens() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "person-vault-rows");
    handle
        .open_own_bytes(dir.path().join("vault.bytes"))
        .expect("the byte store opens");
    command(
        &handle,
        "document.create_text",
        json!({ "id": DOC, "title": "Lease", "body_text": "Terms.", "media_type": "text/plain" }),
        "create-doc",
    );
    let folder = command(
        &handle,
        "container.create",
        json!({ "kind": "folder", "title": "Home papers" }),
        "create-folder",
    )["id"]
        .as_str()
        .expect("the folder")
        .to_owned();
    command(
        &handle,
        "entity.move",
        json!({ "ids": [DOC], "parent": folder }),
        "move-doc",
    );
    let maya = person(&handle, "Maya");
    command(
        &handle,
        "edge.add",
        json!({ "from": DOC, "to": maya, "rel": "about" }),
        "about",
    );

    let page = open(&handle, &format!("person/{maya}"), false);
    assert!(text(&page).contains("In your vault"), "{}", text(&page));
    let opened = first(tap(&handle, page.instance, &format!("with/{DOC}")));
    assert_eq!(opened.room.expect("a room").key, format!("docs/doc/{DOC}"));
}

#[test]
fn a_documents_tag_is_drawn_once() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "doc-tag-once");
    handle
        .open_own_bytes(dir.path().join("vault.bytes"))
        .expect("the byte store opens");
    command(
        &handle,
        "document.create_text",
        json!({ "id": DOC, "title": "Lease", "body_text": "Terms.", "media_type": "text/plain" }),
        "create-doc",
    );
    command(
        &handle,
        "tag.add",
        json!({ "ids": [DOC], "label": "Household" }),
        "tag-doc",
    );

    let page = open(&handle, &format!("docs/doc/{DOC}"), false);
    let drawn = text(&page);
    assert_eq!(drawn.matches("Household").count(), 1, "{drawn}");
}

#[test]
fn any_item_links_to_any_other_from_its_page_or_menu_and_locker_is_not_offered() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "link-anything");
    let id = |made: serde_json::Value| made["id"].as_str().expect("id").to_owned();
    let dinner = id(command(
        &handle,
        "event.propose",
        json!({ "title": "Dinner", "starts": "2026-11-26T19:00", "ends": "2026-11-26T20:00",
                "timing": "floating" }),
        "dinner",
    ));
    let note = id(command(
        &handle,
        "note.create",
        json!({ "title": "Menu ideas", "body": "Soup" }),
        "note",
    ));
    command(
        &handle,
        "locker.add_item",
        json!({ "item_id": ITEM, "title": "Menu login", "type": "login" }),
        "locker",
    );
    let page = open(&handle, &format!("calendar/event/{dinner}"), false);
    let drawn = text(&page);
    assert!(
        drawn.contains("#menu/link-to") && drawn.contains("#link/add"),
        "{drawn}"
    );

    let picker = open(&handle, &format!("person-link/linked/{dinner}"), false);
    let drawn = text(&picker);
    assert!(drawn.contains("Menu ideas"), "{drawn}");
    assert!(!drawn.contains("Menu login"), "Locker stays out: {drawn}");
    assert!(!drawn.contains(&format!("pick/{dinner}")), "{drawn}");
    tap(&handle, picker.instance, &format!("pick/{note}"));
    let drawn = text(&open(&handle, &format!("calendar/event/{dinner}"), false));
    assert!(drawn.contains(&format!("#linked/{note}")), "{drawn}");
    let shown = open(&handle, &format!("notes/note/{note}"), false);
    let counts: Vec<String> = shown
        .room
        .as_ref()
        .and_then(|room| room.header.as_ref())
        .expect("header")
        .keys
        .iter()
        .filter_map(|key| key.menu.as_ref())
        .flat_map(|menu| &menu.sections)
        .flat_map(|section| &section.items)
        .filter(|item| item.selector_id == "header/menu/linked")
        .map(|item| item.value.clone())
        .collect();
    assert_eq!(counts, ["1"], "the note counts its one link");
}
