//! A `#tag` in a note's text is a tag of the note for as long as the text says it. A tag put on by
//! hand stands beside the text and never in it. A rename, merge or delete of a tag changes the words
//! of every note that says it.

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

fn edited(w: &World, note: &str) -> (i64, i64) {
    (
        w.one::<i64>("SELECT updated_at FROM entity WHERE id = ?1", &[note]),
        w.one::<i64>("SELECT edit_version FROM entity WHERE id = ?1", &[note]),
    )
}

#[test]
fn a_tag_put_on_by_hand_stays_out_of_the_text_and_is_not_an_edit() {
    let w = World::new("note_tags_by_hand");
    let id = note(&w, "Packing list\n");
    let before = edited(&w, &id);
    w.ok("tag.add", json!({ "id": &id, "label": "Road trip" }));
    assert_eq!(body_of(&w, &id), "Packing list\n");
    assert_eq!(tags_of(&w, &id), ["Road trip"]);
    w.ok("tag.remove", json!({ "id": &id, "label": "road trip" }));
    assert_eq!(body_of(&w, &id), "Packing list\n");
    assert!(tags_of(&w, &id).is_empty());
    assert_eq!(edited(&w, &id), before);
}

#[test]
fn a_tag_put_on_by_hand_outlives_the_words_typed_past_it() {
    let w = World::new("note_tags_by_hand_stays");
    let id = note(&w, "Sums");
    w.ok("tag.add", json!({ "id": &id, "label": "home" }));
    for body in ["Sums #home", "Sums #homework", "Sums"] {
        w.ok("note.edit", json!({ "id": &id, "body": body }));
        assert!(tags_of(&w, &id).contains(&"home".to_owned()), "{body}");
    }
    assert_eq!(tags_of(&w, &id), ["home"]);
}

#[test]
fn a_tag_in_the_text_is_one_tag_however_it_is_added() {
    let w = World::new("note_tags_once");
    let id = note(&w, "Bag for #trips");
    let added = w.ok("tag.add", json!({ "id": &id, "label": "Trips" }));
    assert_eq!(added["added"], false);
    assert_eq!(body_of(&w, &id), "Bag for #trips");
    assert_eq!(tags_of(&w, &id), ["trips"]);
    w.ok("tag.remove", json!({ "id": &id, "label": "trips" }));
    assert_eq!(body_of(&w, &id), "Bag for");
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
            .contains("“TRAVEL” already exists."),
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

#[test]
fn a_tag_the_text_already_says_put_on_by_hand_too_outlives_the_text() {
    let w = World::new("note_tags_both");
    let id = note(&w, "Pack for #lisbon");
    w.ok("tag.add", json!({ "id": &id, "label": "lisbon" }));
    w.ok(
        "note.edit",
        json!({ "id": &id, "body": "Pack for #lisbon now" }),
    );
    w.ok("note.edit", json!({ "id": &id, "body": "Pack" }));
    assert_eq!(tags_of(&w, &id), ["lisbon"]);
}
