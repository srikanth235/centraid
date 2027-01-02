use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use centraid_domain::apps::people as reads;
use centraid_domain::read::Args;
use serde_json::json;

use super::promise_support::{command, last, open, phone, read, rendered, send, tap, text_change};

fn person(handle: &Handle, title: &str) -> String {
    command(handle, "person.add", json!({ "title": title }), title)["id"]
        .as_str()
        .expect("an id")
        .to_owned()
}

fn step(handle: &Handle, shown: &wire::RoomShown, tag: &str) -> wire::RoomShown {
    last(send(handle, shown, tap(tag)))
}

fn relations(handle: &Handle, person: &str) -> Vec<(String, String, String)> {
    read(
        handle,
        &reads::RELATIONS,
        &Args::new().text("person", person),
    )
    .into_iter()
    .map(|relation| (relation.name, relation.relation, relation.back))
    .collect()
}

fn related(name: &str, word: &str, back: &str) -> Vec<(String, String, String)> {
    vec![(name.to_owned(), word.to_owned(), back.to_owned())]
}

#[test]
fn a_person_and_a_word_are_saved_on_both_pages_with_one_undo() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "relation-add");
    let (ada, mia) = (person(&handle, "Ada Lindell"), person(&handle, "Mia Berg"));
    let page = open(&handle, &format!("person/{ada}"));
    let sheet = step(&handle, &page, "rel/add");
    assert!(rendered(&sheet).contains("Add relationship"));
    let picker = step(&handle, &sheet, "relation/person");
    assert!(!rendered(&picker).contains(&format!("#pick/{ada}")));
    let sheet = step(&handle, &picker, &format!("pick/{mia}"));
    assert!(rendered(&sheet).contains("Who is Mia Berg to Ada?"));
    let sheet = step(&handle, &sheet, "relation/word/sister");
    let drawn = rendered(&sheet);
    for said in [
        "Mia Berg is Ada’s sister. Ada is Mia’s sibling.",
        "Ada is Mia’s",
        "Sibling",
    ] {
        assert!(drawn.contains(said), "{said}: {drawn}");
    }
    assert!(relations(&handle, &ada).is_empty(), "nothing before Add");

    let page = step(&handle, &sheet, "form/save");
    assert!(rendered(&page).contains("Mia Berg · sister"));
    assert_eq!(
        relations(&handle, &ada),
        related("Mia Berg", "sister", "sibling")
    );
    assert_eq!(
        relations(&handle, &mia),
        related("Ada Lindell", "sibling", "sister")
    );
    send(&handle, &page, tap("status/undo"));
    assert!(relations(&handle, &ada).is_empty() && relations(&handle, &mia).is_empty());
}

#[test]
fn an_own_word_leaves_the_other_side_to_the_member_and_a_new_name_is_added_with_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "relation-own");
    let ada = person(&handle, "Ada Lindell");
    let page = open(&handle, &format!("person/{ada}"));
    let sheet = step(&handle, &page, "rel/add");
    let picker = step(&handle, &sheet, "relation/person");
    let picker = last(send(
        &handle,
        &picker,
        text_change("field/picker_query", 1, "Mia Berg"),
    ));
    let sheet = step(&handle, &picker, "pick/new");
    let sheet = last(send(
        &handle,
        &sheet,
        text_change("field/relation_own", 1, "Godmother"),
    ));
    let drawn = rendered(&sheet);
    assert!(drawn.contains("Mia Berg is Ada’s godmother."), "{drawn}");
    assert!(drawn.contains("Not said"), "{drawn}");

    let chooser = step(&handle, &sheet, "relation/back");
    let chooser = last(send(
        &handle,
        &chooser,
        text_change("field/relation_back_own", 1, "Goddaughter"),
    ));
    let sheet = step(&handle, &chooser, "form/save");
    let sheet = last(send(
        &handle,
        &sheet,
        text_change("field/relation_own", 2, "Godmum"),
    ));
    assert!(
        rendered(&sheet).contains("Mia Berg is Ada’s godmum. Ada is Mia’s goddaughter."),
        "{}",
        rendered(&sheet)
    );
    let page = step(&handle, &sheet, "form/save");
    assert!(rendered(&page).contains("Mia Berg · godmum"));
    assert_eq!(
        relations(&handle, &ada),
        related("Mia Berg", "Godmum", "Goddaughter")
    );
    send(&handle, &page, tap("status/undo"));
    assert!(relations(&handle, &ada).is_empty());
    let people = open(&handle, "people");
    assert!(!rendered(&people).contains("Mia Berg"));
}

#[test]
fn a_relationship_is_changed_from_either_page_and_removed_from_both() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "relation-change");
    let (ada, mia) = (person(&handle, "Ada Lindell"), person(&handle, "Mia Berg"));
    command(
        &handle,
        "person.add_relationship",
        json!({ "id": ada, "related_id": mia, "name": "Mia Berg", "kind": "mother" }),
        "relate",
    );
    let page = open(&handle, &format!("person/{mia}"));
    let sheet = step(&handle, &page, &format!("rel/{ada}"));
    assert!(rendered(&sheet).contains("Ada Lindell is Mia’s child. Mia is Ada’s mother."));
    let sheet = step(&handle, &sheet, "relation/word/daughter");
    let page = step(&handle, &sheet, "form/save");
    assert_eq!(
        relations(&handle, &mia),
        related("Ada Lindell", "daughter", "mother")
    );
    let sheet = step(&handle, &page, &format!("rel/{ada}"));
    let page = step(&handle, &sheet, "relation/remove");
    assert!(relations(&handle, &mia).is_empty() && relations(&handle, &ada).is_empty());
    send(&handle, &page, tap("status/undo"));
    assert_eq!(
        relations(&handle, &mia),
        related("Ada Lindell", "daughter", "mother")
    );
}
