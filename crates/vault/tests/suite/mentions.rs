//! `@` mentions in every prose field (#1219 D1): the words of a note, an event, an occurrence, a
//! task, a touch, a workout, a transaction, a person, a reading, a text document and a Locker item
//! compile to `mention` rows at the commit door, one slot per field; a pick
//! from the sheet is pinned to the item; a pin survives a rename, an unrelated edit and an Undo of
//! nothing it names; a Locker item is pinned like any item; and `link.remove_mention` writes the plain
//! title back in whichever field holds the words.

use crate::common;

use centraid_vault::model::Kind;
use common::world::World;
use serde_json::{Value, json};

fn id_of(out: &Value, key: &str) -> String {
    out[key].as_str().expect("an id").to_owned()
}

/// `(slot, wikilink, to, pin)` of an item's mention rows, in key order.
fn rows(w: &World, source: &str) -> Vec<(String, String, Option<String>, Option<String>)> {
    w.vault()
        .read(|c| {
            Ok(c.prepare(
                "SELECT slot, wikilink, x.target_id, CASE WHEN x.binding IN (1, 2) THEN x.target_id END FROM mention m LEFT JOIN mention_match x USING (token_id) WHERE m.token_index IS NOT NULL AND m.source_id = ?1
                  ORDER BY slot, m.token_index",
            )?
            .query_map([common::bind_id(source)], |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    common::column(row, 2)?,
                    common::column(row, 3)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?)
        })
        .expect("mentions")
}

fn person(w: &World, name: &str) -> String {
    id_of(&w.ok("person.add", json!({ "title": name })), "id")
}

#[test]
fn every_text_field_compiles_its_wikilinks() {
    let w = World::new("mention_fields");
    let ana = person(&w, "Ana");
    let ben = person(&w, "Ben");
    let event = id_of(
        &w.ok(
            "event.propose",
            json!({ "title": "Dinner", "starts": "2026-03-02T19:00", "ends": "2026-03-02T21:00",
                    "zone": "Europe/Paris", "rule": "FREQ=WEEKLY",
                    "description": "Bring [[Ana]]" }),
        ),
        "id",
    );
    assert_eq!(rows(&w, &event)[0].1, "Ana");
    assert_eq!(rows(&w, &event)[0].2.as_deref(), Some(ana.as_str()));

    let key = "2026-03-09T19:00:00";
    w.ok(
        "event.edit_occurrence",
        json!({ "id": &event, "original_start": key, "action": "override",
                "description": "Tonight with [[Ben]]" }),
    );
    let held = rows(&w, &event);
    assert_eq!(held.len(), 2, "{held:?}");
    assert_eq!(
        (held[1].0.as_str(), held[1].1.as_str(), held[1].2.as_deref()),
        (key, "Ben", Some(ben.as_str()))
    );
    // Skipping the day back to the series' own words takes its rows away.
    w.ok(
        "event.edit_occurrence",
        json!({ "id": &event, "original_start": key, "action": "restore" }),
    );
    assert_eq!(rows(&w, &event).len(), 1);

    let list = w.made(Kind::TaskList, "Home");
    let task = id_of(
        &w.ok(
            "task.add",
            json!({ "title": "Call", "parent_id": list, "description": "Ask [[Ben]] about [[Nobody]]" }),
        ),
        "id",
    );
    let held = rows(&w, &task);
    assert_eq!(held.len(), 2);
    assert_eq!(held[0].2.as_deref(), Some(ben.as_str()));
    assert_eq!(held[1].2, None, "a title nothing carries waits");

    let touch = id_of(
        &w.ok(
            "touch.log",
            json!({ "people": [&ana], "kind": "Met up", "notes": "With [[Ben]]" }),
        ),
        "id",
    );
    assert_eq!(rows(&w, &touch)[0].2.as_deref(), Some(ben.as_str()));

    let workout = id_of(
        &w.ok(
            "workout.log",
            json!({ "type": "run", "starts": "2026-03-04", "notes": "Ran with [[Ana]]" }),
        ),
        "workout_id",
    );
    assert_eq!(rows(&w, &workout)[0].2.as_deref(), Some(ana.as_str()));

    let account = id_of(
        &w.ok(
            "account.add",
            json!({ "title": "Wallet", "type": "cash", "currency": "USD" }),
        ),
        "id",
    );
    let txn = id_of(
        &w.ok(
            "txn.add",
            json!({ "account_id": account, "posted_on": "2026-03-01", "amount_minor": -500,
                    "title": "Lunch", "memo": "Paid [[Ben]] back" }),
        ),
        "id",
    );
    assert_eq!(rows(&w, &txn)[0].2.as_deref(), Some(ben.as_str()));

    // Edited words recompile; words nobody edited keep their rows.
    w.ok(
        "task.edit",
        json!({ "id": &task, "description": "Ask [[Ana]]" }),
    );
    let held = rows(&w, &task);
    assert_eq!(held.len(), 1);
    assert_eq!(held[0].2.as_deref(), Some(ana.as_str()));
    w.ok("task.edit", json!({ "id": &task, "description": null }));
    assert!(rows(&w, &task).is_empty());
}

#[test]
fn a_pick_is_pinned_and_a_typed_title_is_not() {
    let w = World::new("mention_pins");
    let first = person(&w, "Alex");
    let second = person(&w, "Alex");
    let list = w.made(Kind::TaskList, "Home");
    let task = id_of(
        &w.ok(
            "task.add",
            json!({ "title": "Call", "parent_id": list, "description": "Ring [[Alex]]",
                    "mentions": [{ "title": "Alex", "id": &second }] }),
        ),
        "id",
    );
    let held = rows(&w, &task);
    assert_eq!(
        held.len(),
        1,
        "a pin means one item, not both Alexes: {held:?}"
    );
    assert_eq!(held[0].2.as_deref(), Some(second.as_str()));
    assert_eq!(held[0].3.as_deref(), Some(second.as_str()));

    // A typed one means every live item with the title.
    let typed = id_of(
        &w.ok(
            "task.add",
            json!({ "title": "Other", "parent_id": list, "description": "Ring [[Alex]]" }),
        ),
        "id",
    );
    let held = rows(&w, &typed);
    assert_eq!(held.len(), 2);
    assert!(held.iter().all(|row| row.3.is_none()));

    // The pin survives an edit around it and a rename of its target.
    w.ok(
        "task.edit",
        json!({ "id": &task, "description": "Remember to ring [[Alex]] today" }),
    );
    w.ok(
        "entity.retitle",
        json!({ "id": &second, "title": "Alexandra" }),
    );
    w.ok(
        "task.edit",
        json!({ "id": &task, "description": "Remember to ring [[Alex]] this week" }),
    );
    let held = rows(&w, &task);
    assert_eq!(held.len(), 1);
    assert_eq!(held[0].2.as_deref(), Some(second.as_str()));
    let _ = first;

    w.ok(
        "task.edit",
        json!({ "id": &task, "description": "nothing" }),
    );
    w.ok(
        "task.edit",
        json!({ "id": &task, "description": "[[Alex]]" }),
    );
    let held = rows(&w, &task);
    assert_eq!(held.len(), 1);
    assert_eq!(
        held[0].3.as_deref(),
        Some(second.as_str()),
        "the pick belongs to the title in this text, so the words coming back mean the same item"
    );
}

#[test]
fn a_locker_item_is_pinned_and_an_unknown_pick_is_not() {
    let w = World::new("mention_locker_pin");
    let vault_item = w.made(Kind::LockerItem, "Bank login");
    let list = w.made(Kind::TaskList, "Home");
    let task = id_of(
        &w.ok(
            "task.add",
            json!({ "title": "Pay", "parent_id": list, "description": "See [[Bank login]] and [[Pay]]",
                    "mentions": [{ "title": "Bank login", "id": &vault_item },
                                 { "title": "Pay", "id": "x" }] }),
        ),
        "id",
    );
    let held = rows(&w, &task);
    let pinned: Vec<_> = held.iter().filter_map(|row| row.3.clone()).collect();
    assert_eq!(
        pinned,
        vec![vault_item],
        "only the Locker item is pinned: {held:?}"
    );
}

#[test]
fn removing_a_mention_writes_the_title_back_in_whichever_field_holds_it() {
    let w = World::new("mention_remove");
    let ana = person(&w, "Ana");
    let event = id_of(
        &w.ok(
            "event.propose",
            json!({ "title": "Dinner", "starts": "2026-03-02T19:00", "zone": "Europe/Paris",
                    "rule": "FREQ=WEEKLY", "description": "Bring [[Ana]] and [[Ana]]" }),
        ),
        "id",
    );
    let key = "2026-03-09T19:00:00";
    w.ok(
        "event.edit_occurrence",
        json!({ "id": &event, "original_start": key, "action": "override",
                "description": "Tonight [[Ana]]" }),
    );
    let out = w.ok(
        "link.remove_mention",
        json!({ "source": &event, "target": &ana }),
    );
    assert_eq!(out["unlinked"], json!(true));
    assert_eq!(
        w.one::<String>("SELECT description FROM event WHERE id = ?1", &[&event]),
        "Bring Ana and Ana"
    );
    assert_eq!(
        w.one::<String>(
            "SELECT description FROM occurrence WHERE series_id = ?1",
            &[&event]
        ),
        "Tonight Ana"
    );
    assert!(rows(&w, &event).is_empty());

    let account = id_of(
        &w.ok(
            "account.add",
            json!({ "title": "Wallet", "type": "cash", "currency": "USD" }),
        ),
        "id",
    );
    let txn = id_of(
        &w.ok(
            "txn.add",
            json!({ "account_id": account, "posted_on": "2026-03-01", "amount_minor": -1,
                    "memo": "[[Ana]]" }),
        ),
        "id",
    );
    w.ok(
        "link.remove_mention",
        json!({ "source": &txn, "target": &ana }),
    );
    assert_eq!(
        w.one::<String>("SELECT memo FROM txn WHERE id = ?1", &[&txn]),
        "Ana"
    );
    // An item with no words of its own says so rather than doing nothing.
    let list = w.made(Kind::TaskList, "Home");
    let sentence = w.refused(
        "link.remove_mention",
        json!({ "source": &list, "target": &event }),
    );
    assert!(sentence.contains("no words"), "{sentence}");
}

#[test]
fn a_purged_target_leaves_plain_text_and_a_rename_leaves_the_pin() {
    let w = World::new("mention_purge");
    let ana = person(&w, "Ana");
    let list = w.made(Kind::TaskList, "Home");
    let task = id_of(
        &w.ok(
            "task.add",
            json!({ "title": "Call", "parent_id": list, "description": "Ring [[Ana]] today",
                    "mentions": [{ "title": "Ana", "id": &ana }] }),
        ),
        "id",
    );
    w.ok("entity.retitle", json!({ "id": &ana, "title": "Anabel" }));
    assert_eq!(rows(&w, &task)[0].2.as_deref(), Some(ana.as_str()));
    w.ok("entity.trash", json!({ "ids": [&ana] }));
    w.ok("entity.purge", json!({ "id": &ana }));
    assert_eq!(
        w.one::<String>("SELECT description FROM task WHERE id = ?1", &[&task]),
        "Ring Ana today"
    );
    assert!(rows(&w, &task).is_empty());
}

#[test]
fn an_unlinked_name_is_linked_on_a_tap_pinned_and_exact() {
    let w = World::new("mention_add");
    let first = person(&w, "Ana");
    let second = person(&w, "Ana");
    let list = w.made(Kind::TaskList, "Home");
    let task = id_of(
        &w.ok(
            "task.add",
            json!({ "title": "Call", "parent_id": list,
                    "description": "Ask Ana, not ana or Banana; Ana again" }),
        ),
        "id",
    );
    assert!(rows(&w, &task).is_empty(), "nothing links by itself");
    let out = w.ok(
        "link.add_mention",
        json!({ "source": &task, "target": &second }),
    );
    assert_eq!(out["linked"], json!(true));
    assert_eq!(
        w.one::<String>("SELECT description FROM task WHERE id = ?1", &[&task]),
        "Ask [[Ana]], not ana or Banana; [[Ana]] again"
    );
    let held = rows(&w, &task);
    assert_eq!(held.len(), 2);
    assert!(
        held.iter()
            .all(|row| row.2.as_deref() == Some(second.as_str())
                && row.3.as_deref() == Some(second.as_str()))
    );
    let _ = first;
    let sentence = w.refused(
        "link.add_mention",
        json!({ "source": &task, "target": &second }),
    );
    assert!(sentence.contains("not written out"), "{sentence}");
}

#[test]
fn a_pin_survives_an_undo_a_restored_version_and_a_trash_restore() {
    let w = World::new("mention_pin_history");
    let _first = person(&w, "Alex");
    let second = person(&w, "Alex");
    let note = id_of(
        &w.ok(
            "note.create",
            json!({ "title": "Call", "body": "Ring [[Alex]]",
                    "mentions": [{ "title": "Alex", "id": &second }] }),
        ),
        "id",
    );
    let pinned =
        |w: &World| -> Vec<Option<String>> { rows(w, &note).into_iter().map(|r| r.3).collect() };
    assert_eq!(pinned(&w), [Some(second.clone())]);
    let head = |w: &World| {
        w.one::<i64>(
            "SELECT MAX(seq) FROM revision WHERE entity_id = ?1",
            &[&note],
        )
    };

    // An Undo of the edit that took the words away puts the words back on the same item.
    w.ok("note.edit", json!({ "id": &note, "body": "nothing" }));
    assert!(rows(&w, &note).is_empty());
    let at = head(&w);
    w.ok(
        "history.restore_many",
        json!({ "items": [{ "id": &note, "seq": at, "expected_rev": at }] }),
    );
    assert_eq!(pinned(&w), [Some(second.clone())], "Undo keeps the pin");

    // So does restoring an earlier version.
    w.ok("note.edit", json!({ "id": &note, "body": "other words" }));
    let seq = w.one::<i64>(
        "SELECT MIN(seq) FROM revision WHERE entity_id = ?1 AND body = 'Ring [[Alex]]'",
        &[&note],
    );
    w.ok("note.restore_version", json!({ "id": &note, "seq": seq }));
    assert_eq!(
        pinned(&w),
        [Some(second.clone())],
        "a restored version keeps the pin"
    );

    // And a trash and restore of the note, or of the item it names.
    w.ok("entity.trash", json!({ "ids": [&note] }));
    w.ok("entity.restore", json!({ "ids": [&note] }));
    w.ok("entity.trash", json!({ "ids": [&second] }));
    w.ok("entity.restore", json!({ "ids": [&second] }));
    assert_eq!(pinned(&w), [Some(second)], "Trash and restore keep the pin");
}

#[test]
fn every_prose_field_of_an_item_takes_a_pin_in_its_own_slot() {
    let mut w = World::new("mention_prose_fields");
    w.scratch = common::Scratch::founded_with_blobs("mention_prose_fields_blobs").expect("a vault");
    let first = person(&w, "Lia");
    let lia = person(&w, "Lia");
    let pin = json!([{ "title": "Lia", "id": &lia }]);

    let ada = id_of(
        &w.ok(
            "person.save",
            json!({ "create": true, "title": "Ada", "role": "Friend of [[Lia]]",
                    "org": "Maths club", "met": "Through [[Lia]]", "nickname": "A",
                    "contacts": [], "dates": [], "mentions": pin }),
        ),
        "id",
    );
    let held = rows(&w, &ada);
    assert_eq!(
        held.iter()
            .map(|r| (r.0.as_str(), r.3.as_deref()))
            .collect::<Vec<_>>(),
        [("met", Some(lia.as_str())), ("role", Some(lia.as_str()))],
        "{held:?}"
    );

    let note = id_of(
        &w.ok(
            "note.create",
            json!({ "title": "", "body": "A good day", "journal_on": "2026-03-02",
                    "mood": "Glad for [[Lia]]", "mentions": pin }),
        ),
        "id",
    );
    assert_eq!(rows(&w, &note)[0].0, "mood");
    assert_eq!(rows(&w, &note)[0].3.as_deref(), Some(lia.as_str()));

    let event = id_of(
        &w.ok(
            "event.propose",
            json!({ "title": "Dinner", "starts": "2026-03-02T19:00", "zone": "Europe/Paris",
                    "location": "At [[Lia]]'s", "mentions": pin }),
        ),
        "id",
    );
    assert_eq!(rows(&w, &event)[0].0, "location");
    assert_eq!(rows(&w, &event)[0].3.as_deref(), Some(lia.as_str()));

    let reading = id_of(
        &w.ok(
            "reading.add",
            json!({ "metric": "weight_kg", "at": "2026-03-04T07:00:00Z", "value": 72.4,
                    "context": "After a run with [[Lia]]", "mentions": pin }),
        ),
        "id",
    );
    assert_eq!(rows(&w, &reading)[0].0, "context");
    assert_eq!(rows(&w, &reading)[0].3.as_deref(), Some(lia.as_str()));

    let doc = id_of(
        &w.ok(
            "document.create_text",
            json!({ "title": "Packing", "body_text": "Ask [[Lia]]", "mentions": pin }),
        ),
        "id",
    );
    assert_eq!(rows(&w, &doc)[0].0, "");
    assert_eq!(rows(&w, &doc)[0].3.as_deref(), Some(lia.as_str()));
    w.ok(
        "document.edit",
        json!({ "id": &doc, "body_text": "Ask [[Lia]] and [[Lia]]" }),
    );
    assert_eq!(
        rows(&w, &doc).len(),
        2,
        "the pick holds for the words typed again"
    );
    w.ok(
        "link.remove_mention",
        json!({ "source": &doc, "target": &lia }),
    );
    assert!(rows(&w, &doc).is_empty());
    assert_eq!(
        w.one::<String>(
            "SELECT d.text FROM document doc JOIN derivative d ON d.blob = doc.blob
              AND d.variant = 'text' WHERE doc.id = ?1",
            &[&doc]
        ),
        "Ask Lia and Lia"
    );

    // Locker `notes` are sealed under K, so a plaintext notes field cannot be written or scanned.
    let item = w.mint();
    assert!(
        !w.refused(
            "locker.add_item",
            json!({ "item_id": &item, "type": "note", "title": "Spare key",
                    "fields": [{ "field_key": "notes", "value": "Left with [[Lia]]" }] }),
        )
        .is_empty()
    );
    let _ = first;
}

#[test]
fn hand_typed_wikilink_is_pinned_when_target_is_renamed_without_touching_note() {
    let w = World::new("mention_pin_on_rename");
    let alex = person(&w, "Alex");
    let note = id_of(
        &w.ok(
            "note.create",
            json!({ "title": "Meetup", "body": "Met with [[Alex]] today" }),
        ),
        "id",
    );
    let updated_before: i64 = w.one("SELECT updated_at FROM entity WHERE id = ?1", &[&note]);
    assert_eq!(rows(&w, &note)[0].2.as_deref(), Some(alex.as_str()));
    assert_eq!(rows(&w, &note)[0].3, None);

    w.ok(
        "entity.retitle",
        json!({ "id": &alex, "title": "Alex Rivera" }),
    );
    let updated_after: i64 = w.one("SELECT updated_at FROM entity WHERE id = ?1", &[&note]);
    assert_eq!(
        updated_before, updated_after,
        "rename must not rewrite note"
    );
    assert_eq!(rows(&w, &note)[0].2.as_deref(), Some(alex.as_str()));
    assert_eq!(rows(&w, &note)[0].3.as_deref(), Some(alex.as_str()));

    // Editing the note later still preserves the pin to `alex` for `[[Alex]]`.
    w.ok(
        "note.edit",
        json!({ "id": &note, "body": "Met with [[Alex]] today for coffee" }),
    );
    assert_eq!(rows(&w, &note)[0].2.as_deref(), Some(alex.as_str()));
    assert_eq!(rows(&w, &note)[0].3.as_deref(), Some(alex.as_str()));
}

#[test]
fn wikilink_aliases_anchors_and_embeds_resolve_and_unlink_cleanly() {
    let w = World::new("mention_alias_anchor_embed");
    let hotel = id_of(
        &w.ok("note.create", json!({ "title": "Hotel", "body": "" })),
        "id",
    );
    let plan = id_of(
        &w.ok("note.create", json!({ "title": "Plan", "body": "" })),
        "id",
    );
    let note = id_of(
        &w.ok(
            "note.create",
            json!({
                "title": "Trip",
                "body": "Stay at [[Hotel|the hotel]], check [[Plan#Day 1]], and ![[Hotel#Map|hotel map]]."
            }),
        ),
        "id",
    );
    let links = rows(&w, &note);
    assert_eq!(links.len(), 3);
    assert_eq!(links[0].1, "Hotel");
    assert_eq!(links[0].2.as_deref(), Some(hotel.as_str()));
    assert_eq!(links[1].1, "Plan");
    assert_eq!(links[1].2.as_deref(), Some(plan.as_str()));
    assert_eq!(links[2].1, "Hotel");
    assert_eq!(links[2].2.as_deref(), Some(hotel.as_str()));

    w.ok(
        "link.remove_mention",
        json!({ "source": &note, "target": &hotel }),
    );
    let body: String = w.one("SELECT body FROM note WHERE id = ?1", &[&note]);
    assert_eq!(
        body,
        "Stay at the hotel, check [[Plan#Day 1]], and hotel map."
    );
}

#[test]
fn separate_picks_with_the_same_spelling_survive_edits_and_unlink_independently() {
    let w = World::new("same_title_picks");
    let a = person(&w, "Alex");
    let b = person(&w, "Alex");
    let note = id_of(
        &w.ok(
            "note.create",
            json!({
                "title":"Call","body":"[[Alex]] then [[Alex]]",
                "mentions":[{"title":"Alex","id":a},{"title":"Alex","id":b}]
            }),
        ),
        "id",
    );
    let picks = || rows(&w, &note).into_iter().map(|r| r.3).collect::<Vec<_>>();
    assert_eq!(picks(), vec![Some(a.clone()), Some(b.clone())]);
    w.ok(
        "note.edit",
        json!({"id":note,"body":"Today [[Alex]] then [[Alex]]"}),
    );
    assert_eq!(picks(), vec![Some(a.clone()), Some(b.clone())]);
    w.ok("link.remove_mention", json!({"source":note,"target":a}));
    assert_eq!(picks(), vec![Some(b)]);
}

#[test]
fn a_link_follows_its_note_through_trash_and_back_whatever_is_edited_meanwhile() {
    let w = World::new("mention_trash_follows");
    let plan = id_of(
        &w.ok("note.create", json!({ "title": "Old plan", "body": "x" })),
        "id",
    );
    let note = id_of(
        &w.ok(
            "note.create",
            json!({ "title": "Trip", "body": "See [[Old plan]]" }),
        ),
        "id",
    );
    let points_at = |w: &World| -> Vec<Option<String>> {
        let mut found: Vec<_> = rows(w, &note).into_iter().map(|row| row.2).collect();
        found.sort();
        found
    };
    assert_eq!(points_at(&w), [Some(plan.clone())]);

    w.ok("entity.trash", json!({ "ids": [&plan] }));
    w.ok(
        "note.edit",
        json!({ "id": &note, "body": "- [x] See [[Old plan]]" }),
    );
    assert_eq!(points_at(&w), [Some(plan.clone())], "an edit keeps it");

    w.ok("entity.restore", json!({ "ids": [&plan] }));
    assert_eq!(points_at(&w), [Some(plan.clone())]);

    w.ok("entity.trash", json!({ "ids": [&plan] }));
    let again = id_of(
        &w.ok("note.create", json!({ "title": "Old plan", "body": "y" })),
        "id",
    );
    let mut both = vec![Some(plan.clone()), Some(again)];
    both.sort();
    assert_eq!(points_at(&w), both, "a new note of the name takes the link");
}

#[test]
fn a_link_typed_while_its_note_is_in_trash_is_mended_by_the_restore() {
    let w = World::new("mention_restore_mends");
    let plan = id_of(
        &w.ok("note.create", json!({ "title": "Old plan", "body": "x" })),
        "id",
    );
    w.ok("entity.trash", json!({ "ids": [&plan] }));
    let note = id_of(
        &w.ok(
            "note.create",
            json!({ "title": "Trip", "body": "See [[old plan]]" }),
        ),
        "id",
    );
    let version =
        |w: &World| w.one::<i64>("SELECT edit_version FROM entity WHERE id = ?1", &[&note]);
    let before = version(&w);
    assert_eq!(rows(&w, &note)[0].2, None);
    w.ok("entity.restore", json!({ "ids": [&plan] }));
    assert_eq!(rows(&w, &note)[0].2, Some(plan));
    assert_eq!(
        version(&w),
        before,
        "the note that holds the link is not edited"
    );
}
