//! A completed source walk settles absent records against a keyed seen set.

use crate::common;

use common::follow::{CONTACTS, Follow, contacts_origin};
use serde_json::{Value, json};

fn view(records: &[(String, Value)]) -> Vec<(&str, Value)> {
    records
        .iter()
        .map(|(external_id, fields)| (external_id.as_str(), fields.clone()))
        .collect()
}

#[test]
fn a_large_complete_contacts_walk_trashes_only_the_one_missing_source_key() {
    let follow = Follow::new("follow-absence-keyset");
    let records: Vec<(String, Value)> = (0..600)
        .map(|number| {
            (
                format!("contact-{number:04}"),
                json!({ "title": format!("Contact {number:04}") }),
            )
        })
        .collect();
    let origin = contacts_origin("icloud-contacts", "phone-one");
    let first = view(&records);
    follow.pass(CONTACTS, origin.clone(), &first, true);

    let missing = follow.by_title("person", "Contact 0000");
    let remaining: Vec<_> = records
        .iter()
        .filter(|(external_id, _)| external_id != "contact-0000")
        .cloned()
        .collect();
    let second = view(&remaining);
    follow.pass(CONTACTS, origin, &second, true);

    assert!(follow.trashed(&missing));
    for (external_id, _) in remaining.iter().take(10) {
        let title = format!("Contact {}", &external_id[8..]);
        let id = follow.by_title("person", &title);
        assert!(!follow.trashed(&id), "{external_id} was still present");
    }
}
