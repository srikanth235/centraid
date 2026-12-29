//! The picker of people puts them on a document with Done and takes them off again. "Link to…" adds
//! a link with a tap and takes one off with another.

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
fn the_person_picker_searches_and_done_puts_a_person_on_and_takes_them_off() {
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
    assert!(field.save.is_some(), "Done saves the ticks: {drawn}");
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
    tap(&handle, picker.instance, "form/save");
    assert_eq!(people_on(&handle, DOC, "about"), vec![maya.clone()]);

    let picker = open(&handle, &route, false);
    let drawn = text(&picker);
    assert!(
        drawn.contains("selected"),
        "a person already linked wears a mark: {drawn}"
    );
    tap(&handle, picker.instance, &format!("pick/{maya}"));
    tap(&handle, picker.instance, "form/save");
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
    command(
        &handle,
        "note.create",
        json!({"title":"Priya journal", "body":"Hidden detail"}),
        "unrelated-note",
    );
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
    assert!(
        !drawn.contains("Priya journal") && !drawn.contains("Hidden detail"),
        "{drawn}"
    );
    let narrowed = first(change_text(
        &handle,
        picker.instance,
        "field/picker_query",
        "Priya",
    ));
    let drawn = text(&narrowed);
    assert!(
        drawn.contains(&format!("pick/{priya}"))
            && !drawn.contains("Priya journal")
            && !drawn.contains("Hidden detail"),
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
    let shown = text(&open(&handle, &format!("notes/note/{note}/linked"), false));
    assert!(shown.contains(&format!("#linked/{dinner}")), "{shown}");
}

#[test]
fn a_document_and_a_person_show_every_person_beyond_the_first_fifty() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "many-people");
    handle
        .open_own_bytes(dir.path().join("vault.bytes"))
        .expect("the byte store opens");
    command(
        &handle,
        "document.create_text",
        json!({
            "id":DOC,"title":"Roster","body_text":"Club","media_type":"text/plain"
        }),
        "roster",
    );
    let manager = person(&handle, "Manager");
    for i in 0..51 {
        let name = format!("Member {i:02}");
        let id = person(&handle, &name);
        command(
            &handle,
            "person.add_relationship",
            json!({
                 "id":manager,"related_id":id,"kind":"report","name":name
            }),
            &format!("report-{i}"),
        );
        command(
            &handle,
            "edge.add",
            json!({"from":DOC,"to":id,"rel":"about"}),
            &format!("about-{i}"),
        );
    }
    for route in [format!("docs/doc/{DOC}"), format!("person/{manager}")] {
        let shown = text(&open(&handle, &route, true));
        for i in 0..51 {
            assert!(shown.contains(&format!("Member {i:02}")), "{route}, {i}");
        }
    }
}

#[test]
fn a_document_can_pick_one_of_two_notes_with_the_same_name_by_its_words() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "note-link-preview");
    handle
        .open_own_bytes(dir.path().join("vault.bytes"))
        .expect("open store");
    command(
        &handle,
        "document.create_text",
        json!({"id": DOC, "title":"Ruby Document","body_text":"DeepQuartz", "media_type":"text/plain"}),
        "doc",
    );
    let make = |key: &str, body: &str| {
        command(
            &handle,
            "note.create",
            json!({"title":"Ruby Journal", "body":body}),
            key,
        )["id"]
            .as_str()
            .expect("note")
            .to_owned()
    };
    let first_note = make("one", "# Ruby Journal\n- [ ] DeepQuartz plan");
    let second_note = make("two", "River walk");
    let trashed = make("trash", "DeepQuartz old draft");
    command(&handle, "entity.trash", json!({"ids":[trashed]}), "remove");
    let picker = open(&handle, &format!("person-link/linked/{DOC}"), false);
    let check_pair = |drawn: String| {
        assert!(
            drawn.contains("snippet=\"DeepQuartz plan\"")
                && drawn.contains("snippet=\"River walk\""),
            "{drawn}"
        );
        assert!(
            !drawn.contains("old draft") && !drawn.contains(&format!("#pick/{DOC}")),
            "{drawn}"
        );
    };
    check_pair(text(&picker));
    check_pair(text(&first(change_text(
        &handle,
        picker.instance,
        "field/picker_query",
        "Ruby",
    ))));
    let narrowed = first(super::room_support::change_text_seq(
        &handle,
        picker.instance,
        "field/picker_query",
        2,
        "DeepQuart",
    ));
    let drawn = text(&narrowed);
    assert!(drawn.contains(&format!("#pick/{first_note}")), "{drawn}");
    assert!(
        !drawn.contains(&format!("#pick/{second_note}")) && !drawn.contains("old draft"),
        "{drawn}"
    );
    tap(&handle, narrowed.instance, &format!("pick/{first_note}"));
    let linked = reader(&handle)
        .run(&entity_reads::LINKED, &Args::new().text("id", DOC))
        .expect("links");
    assert_eq!(linked.rows, [first_note]);
    command(
        &handle,
        "entity.trash",
        json!({"ids":[DOC]}),
        "delete-source",
    );
    let stale = text(&open(&handle, &format!("person-link/linked/{DOC}"), false));
    assert!(
        !stale.contains("#pick/") && !stale.contains("DeepQuartz"),
        "{stale}"
    );
}

#[test]
fn an_own_word_is_said_from_the_other_persons_side() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "relation-words");
    let (ada, mia, leo) = (
        person(&handle, "Ada"),
        person(&handle, "Mia"),
        person(&handle, "Leo"),
    );
    for (other, name, kind) in [(&mia, "Mia", "godmother"), (&leo, "Leo", "father")] {
        command(
            &handle,
            "person.add_relationship",
            json!({ "id": ada, "related_id": other, "name": name, "kind": kind }),
            name,
        );
    }
    let page = |id: &str| text(&open(&handle, &format!("person/{id}"), true));
    let shown = page(&ada);
    assert!(
        shown.contains("Mia · godmother") && shown.contains("Leo · father"),
        "{shown}"
    );
    assert!(page(&mia).contains("Ada · Mia is their godmother"));
    assert!(page(&leo).contains("Ada · child"));
    let words = text(&open(&handle, "people/relations", true));
    assert!(
        words.contains("Godmother") && !words.contains("\"Related\""),
        "{words}"
    );
}
