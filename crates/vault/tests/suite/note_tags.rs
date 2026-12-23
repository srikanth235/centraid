//! A note's tags are the `#tags` in its text: saving keeps the edges equal to the words, a tag put
//! on or taken off by hand writes or strikes its `#tag`, and a rename, merge or delete of the tag
//! changes the words of every note that says it.

use crate::common::world::World;
use serde_json::json;

fn tags_of(w: &World, note: &str) -> Vec<String> {
    w.strings(
        "SELECT e.title FROM edge x JOIN entity e ON e.id = x.to_id
          WHERE x.from_id = ?1 AND x.rel = 'tagged' ORDER BY e.title",
        &[note],
    )
}

fn body_of(w: &World, note: &str) -> String {
    w.one::<String>("SELECT body FROM note WHERE id = ?1", &[note])
}

fn note(w: &World, body: &str) -> String {
    w.ok("note.create", json!({ "title": "N", "body": body }))["id"]
        .as_str()
        .expect("a note")
        .to_owned()
}

#[test]
fn saving_a_note_makes_its_tags_the_hash_tags_of_its_text() {
    let w = World::new("note_tags_sync");
    let id = note(&w, "# Plan\nfor #Work and #road-trip");
    assert_eq!(tags_of(&w, &id), ["Work", "road-trip"]);
    w.ok(
        "note.edit",
        json!({ "id": &id, "body": "# Plan\nfor #work" }),
    );
    assert_eq!(tags_of(&w, &id), ["Work"], "one word, whatever its case");
    w.ok(
        "note.edit",
        json!({ "id": &id, "body": "# Plan #1\nno tags" }),
    );
    assert!(tags_of(&w, &id).is_empty(), "a heading is not a tag");
}

#[test]
fn accents_case_and_spaces_name_one_tag() {
    let w = World::new("note_tags_fold");
    let a = note(&w, "#Café");
    let b = note(&w, "#cafe");
    w.ok("tag.add", json!({ "id": &b, "label": "  CAFÉ " }));
    assert_eq!(
        w.one::<i64>("SELECT COUNT(*) FROM grouping WHERE kind = 'tag'", &[]),
        1
    );
    assert_eq!(tags_of(&w, &a), tags_of(&w, &b));
}

#[test]
fn a_tag_added_or_removed_by_hand_writes_and_strikes_its_hash_tag() {
    let w = World::new("note_tags_by_hand");
    let id = note(&w, "Packing list");
    w.ok("tag.add", json!({ "id": &id, "label": "Road trip" }));
    assert_eq!(body_of(&w, &id), "Packing list\n\n#Road-trip");
    assert_eq!(tags_of(&w, &id), ["Road trip"]);
    w.ok("tag.remove", json!({ "id": &id, "label": "road trip" }));
    assert_eq!(body_of(&w, &id), "Packing list");
    assert!(tags_of(&w, &id).is_empty());
}

#[test]
fn renaming_merging_and_deleting_a_tag_change_the_words_that_say_it() {
    let w = World::new("note_tags_rename");
    let (one, two) = (note(&w, "a #trip b"), note(&w, "#travel"));
    let trip = w.one::<String>(
        "SELECT id FROM grouping WHERE kind = 'tag' AND key = 'trip'",
        &[],
    );
    let travel = w.one::<String>(
        "SELECT id FROM grouping WHERE kind = 'tag' AND key = 'travel'",
        &[],
    );
    w.ok("entity.retitle", json!({ "id": &trip, "title": "Journey" }));
    assert_eq!(body_of(&w, &one), "a #Journey b");
    assert_eq!(tags_of(&w, &one), ["Journey"]);
    assert!(
        w.refused("entity.retitle", json!({ "id": &trip, "title": "TRAVEL" }))
            .contains("There’s already a tag called “TRAVEL”. Merge the two instead."),
    );
    w.ok("concept.merge", json!({ "from": &trip, "into": &travel }));
    assert_eq!(body_of(&w, &one), "a #travel b");
    assert_eq!(tags_of(&w, &one), tags_of(&w, &two));
    w.ok("entity.purge", json!({ "id": &travel }));
    assert_eq!(body_of(&w, &one), "a b");
    assert_eq!(
        w.one::<i64>("SELECT COUNT(*) FROM grouping WHERE kind = 'tag'", &[]),
        0
    );
    assert_eq!(body_of(&w, &two), "");
}
