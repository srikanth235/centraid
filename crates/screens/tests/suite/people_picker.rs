//! One picker of people for a document's About, a list and a merge: the likely first, a number or an
//! address beside each name, and where several can be chosen, ticks that Done saves with one Undo.

use centraid_core::Handle;
use centraid_domain::apps::people as people_reads;
use centraid_domain::read::Args;
use serde_json::json;

use super::promise_support::{
    command, last, open, phone, push, read, rendered, send, tap, text_change,
};

fn person(handle: &Handle, title: &str, reach: Option<(&str, &str)>) -> String {
    let id = command(
        handle,
        "person.add",
        json!({ "title": title }),
        &format!("add-{title}-{reach:?}"),
    )["id"]
        .as_str()
        .expect("the person's id")
        .to_owned();
    if let Some((kind, value)) = reach {
        command(
            handle,
            "person.save_contact_point",
            json!({ "id": id, "kind": kind, "value": value }),
            &format!("reach-{id}"),
        );
    }
    id
}

fn members(handle: &Handle, list: &str) -> Vec<String> {
    read(
        handle,
        &people_reads::LIST_MEMBERS,
        &Args::new().text("list", list),
    )
    .into_iter()
    .map(|person| person.id)
    .collect()
}

fn list(handle: &Handle) -> String {
    command(
        handle,
        "container.create",
        json!({ "kind": "list", "title": "Friends" }),
        "list",
    )["id"]
        .as_str()
        .expect("the list's id")
        .to_owned()
}

#[test]
fn several_people_go_into_a_list_together_and_come_out_with_one_undo() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "picker-list");
    let friends = list(&handle);
    let ada = person(&handle, "Ada Lindell", Some(("phone", "+44 7700 900111")));
    let twin = person(&handle, "Ada Lindell", Some(("email", "ada@example.com")));
    person(&handle, "Ravi", None);

    let page = open(&handle, &format!("people/list/{friends}"));
    assert!(rendered(&page).contains("#key/add"), "{}", rendered(&page));
    let picker = push(&handle, &format!("people/list/{friends}/add"));
    let drawn = rendered(&picker);
    assert!(
        drawn.contains("Add to Friends")
            && drawn.contains("+44 7700 900111")
            && drawn.contains("ada@example.com"),
        "{drawn}"
    );
    send(&handle, &picker, tap(&format!("pick/{ada}")));
    let picker = last(send(&handle, &picker, tap(&format!("pick/{twin}"))));
    assert!(members(&handle, &friends).is_empty(), "nothing before Done");

    let page = last(send(&handle, &picker, tap("form/save")));
    let drawn = rendered(&page);
    assert!(drawn.contains("2 people added"), "{drawn}");
    let mut both = vec![ada, twin];
    both.sort();
    assert_eq!(members(&handle, &friends), both);

    let undo = page
        .room
        .as_ref()
        .and_then(|room| room.status_line.as_ref())
        .expect("a message")
        .action_selector_id
        .clone();
    send(&handle, &page, tap(&undo));
    assert!(members(&handle, &friends).is_empty(), "one Undo for both");
}

#[test]
fn a_name_nobody_has_is_offered_as_a_new_person_and_saved_with_done() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "picker-new");
    let friends = list(&handle);
    person(&handle, "Ravi", None);

    let route = format!("people/list/{friends}/add");
    open(&handle, &format!("people/list/{friends}"));
    let picker = push(&handle, &route);
    let picker = last(send(
        &handle,
        &picker,
        text_change("field/picker_query", 1, "Mina Osei"),
    ));
    let drawn = rendered(&picker);
    assert!(
        drawn.contains("Nobody matches") && drawn.contains("New person “Mina Osei”"),
        "{drawn}"
    );
    let picker = last(send(&handle, &picker, tap("pick/new")));
    let drawn = rendered(&picker);
    assert!(
        drawn.contains("Mina Osei") && drawn.contains("Ravi"),
        "the search is over and the new name is ticked: {drawn}"
    );
    let held = read(&handle, &people_reads::PICKS, &Args::new());
    assert!(
        held.iter().all(|person| person.title != "Mina Osei"),
        "nobody is added before Done"
    );
    send(&handle, &picker, tap("form/save"));
    let named: Vec<String> = read(
        &handle,
        &people_reads::LIST_MEMBERS,
        &Args::new().text("list", &friends),
    )
    .into_iter()
    .map(|person| person.title)
    .collect();
    assert_eq!(named, ["Mina Osei"]);
}

#[test]
fn who_shares_a_name_or_a_number_comes_first_when_merging() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "picker-merge");
    for name in ["Aaron", "Bea", "Cy"] {
        person(&handle, name, None);
    }
    let ada = person(&handle, "Ada Lindell", Some(("phone", "+44 7700 900111")));
    let twin = person(&handle, "Ada Lindell", Some(("email", "ada@example.com")));
    let other = person(&handle, "Zed", Some(("phone", "+44 7700 900111")));
    command(
        &handle,
        "person.add",
        json!({ "title": "Yusuf", "met": "Through Ada" }),
        "met-through-ada",
    );

    open(&handle, &format!("person/{ada}"));
    let picker = push(&handle, &format!("person/{ada}/merge"));
    let drawn = rendered(&picker);
    let at = |what: &str| {
        drawn
            .find(what)
            .unwrap_or_else(|| panic!("{what}: {drawn}"))
    };
    assert!(drawn.contains("Merge Ada Lindell into"), "{drawn}");
    assert!(
        at("Likely") < at(&twin) && at(&twin) < at("Everyone") && at(&other) < at("Everyone"),
        "{drawn}"
    );
    assert!(at("Everyone") < at("Aaron"), "{drawn}");
    assert!(
        at("Everyone") < at("Yusuf"),
        "only the name says who: {drawn}"
    );
    assert!(!drawn.contains(&format!("pick/{ada}")), "{drawn}");

    let question = push(&handle, &format!("person/{ada}/merge/{twin}"));
    let drawn = rendered(&question);
    assert!(
        drawn.contains("Merge both into one Ada Lindell?")
            && drawn.contains("+44 7700 900111 and ada@example.com will be one person.")
            && drawn.contains("Numbers, dates, touches and notes move to Ada Lindell."),
        "{drawn}"
    );
}

#[test]
fn someone_who_may_be_here_twice_is_offered_once_and_can_be_kept_as_two() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "doubles");
    let ada = person(&handle, "Ada Lindell", Some(("phone", "+44 7700 900111")));
    let twin = person(&handle, "ada lindell", Some(("email", "ada@example.com")));
    person(&handle, "Ravi", None);

    let people = open(&handle, "people");
    let drawn = rendered(&people);
    assert!(drawn.contains("1 may be a double"), "{drawn}");
    let question = last(send(&handle, &people, tap("double")));
    assert_eq!(
        question.room.as_ref().expect("room").key,
        format!("person/{twin}/merge/{ada}"),
        "who was here first stays"
    );
    let merged = last(send(&handle, &question, tap("confirm/yes")));
    let drawn = rendered(&merged);
    assert!(
        drawn.contains("Merged") && drawn.contains("ada@example.com"),
        "{drawn}"
    );

    person(&handle, "Ravi", Some(("phone", "+44 7700 900222")));
    let people = open(&handle, "people");
    assert!(rendered(&people).contains("1 may be a double"));
    let people = last(send(&handle, &people, tap("double/apart")));
    assert!(!rendered(&people).contains("may be a double"));
    assert!(!rendered(&open(&handle, "people")).contains("may be a double"));
    assert_eq!(read(&handle, &people_reads::DOUBLES, &Args::new()).len(), 1);
}

#[test]
fn what_the_phone_brought_is_said_until_it_is_seen() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "came-in");
    let pass = |ids: &[&str], key: &str| {
        command(
            &handle,
            "follow.contacts",
            json!({
                "origin": { "ref": "phone", "label": "Contacts", "device_id": "device" },
                "records": ids.iter().map(|id| json!({
                    "external_id": id, "device_id": "device", "fields": { "title": format!("Person {id}") },
                })).collect::<Vec<_>>(),
                "complete": true,
            }),
            key,
        );
    };
    pass(&["a", "b"], "first");
    let people = open(&handle, "people");
    assert!(
        rendered(&people).contains("2 people came in"),
        "{}",
        rendered(&people)
    );
    let people = last(send(&handle, &people, tap("arrived/seen")));
    assert!(!rendered(&people).contains("came in"));
    pass(&["a", "b", "c"], "second");
    assert!(rendered(&open(&handle, "people")).contains("1 person came in"));
}

#[test]
fn relations_are_renamed_from_people_and_a_taken_name_offers_merge() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "relations");
    let (ada, bea) = (person(&handle, "Ada", None), person(&handle, "Bea", None));
    command(
        &handle,
        "edge.add",
        json!({ "from": ada, "rel": "related", "to": bea, "label": "mentor" }),
        "relate",
    );
    let page = open(&handle, "people/relations");
    let drawn = rendered(&page);
    assert!(
        drawn.contains("\"Mentor\"")
            && drawn.contains("1 person")
            && drawn.contains("Catch-ups")
            && drawn.contains("Tap one to rename it."),
        "{drawn}"
    );
    let mentor = read(
        &handle,
        &people_reads::LABELS,
        &Args::new().text("kind", "relation"),
    )
    .into_iter()
    .find(|kind| kind.title == "mentor")
    .expect("the relation");
    let rename = last(send(&handle, &page, tap(&format!("kind/{}", mentor.id))));
    let taken = last(send(
        &handle,
        &rename,
        text_change("field/name", 1, "Related"),
    ));
    let drawn = rendered(&taken);
    assert!(
        drawn.contains("already exists") && drawn.contains("Merge"),
        "{drawn}"
    );
}

#[test]
fn a_number_just_added_takes_the_keyboard_and_reads_as_what_it_is() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "contact-focus");
    let form = open(&handle, "people/new");
    let form = last(send(&handle, &form, tap("repeat/contacts/add")));
    let drawn = rendered(&form);
    assert!(
        drawn
            .lines()
            .any(|line| line.contains("Phone, email or link") && line.contains("focused")),
        "{drawn}"
    );

    let ada = person(&handle, "Ada", None);
    for (kind, value) in [("phone", "+44 7700 900111"), ("email", "ada@example.com")] {
        command(
            &handle,
            "person.save_contact_point",
            json!({ "id": ada, "kind": kind, "value": value, "label": "home" }),
            kind,
        );
    }
    let page = rendered(&open(&handle, &format!("person/{ada}")));
    assert!(
        page.contains("\"Home\" \"+44 7700 900111\"")
            && page.contains("\"Home email\" \"ada@example.com\""),
        "{page}"
    );
}
