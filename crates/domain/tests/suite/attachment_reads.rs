//! Attachment footers include both a capture's canonical home and an explicit library reference.

use crate::common;

use std::collections::BTreeSet;

use centraid_domain::apps::entity;
use centraid_domain::read::Args;
use common::World;
use serde_json::json;

fn ids(rows: impl IntoIterator<Item = String>) -> BTreeSet<String> {
    rows.into_iter().collect()
}

#[test]
fn attachment_reads_union_homed_captures_and_library_edges_once() {
    let world = World::new("attachment-read-home-and-library");
    let account = world.made(
        "account.add",
        json!({ "title": "Checking", "type": "checking", "currency": "USD" }),
    );
    let txn = world.made(
        "transaction.add",
        json!({
            "account_id": account,
            "posted_on": "2026-11-28",
            "amount": "12.00", "flow": "out",
            "title": "Lunch",
        }),
    );
    let home_photo = world.made(
        "photo.add",
        json!({
            "blob": format!("{:064x}", 1),
            "size": 1,
            "media_type": "image/png",
            "title": "Receipt capture",
            "parent_id": txn,
        }),
    );
    let home_document = world.made(
        "document.add",
        json!({
            "blob": format!("{:064x}", 2),
            "size": 2,
            "media_type": "application/pdf",
            "title": "Statement capture",
            "parent_id": txn,
        }),
    );
    let library_photo = world.made(
        "photo.add",
        json!({
            "blob": format!("{:064x}", 3),
            "size": 3,
            "media_type": "image/png",
            "title": "Existing library photo",
        }),
    );
    // An explicit attached edge may coexist with home ownership. The read returns that entity once.
    world.ok(
        "edge.add",
        json!({ "from": txn, "rel": "attached", "to": home_photo }),
    );
    world.ok(
        "edge.add",
        json!({ "from": txn, "rel": "attached", "to": library_photo }),
    );

    let expected = ids([
        home_photo.clone(),
        home_document.clone(),
        library_photo.clone(),
    ]);
    let reader = world.reader();
    let generic = reader
        .run(&entity::ATTACHMENTS, &Args::new().text("id", &txn))
        .expect("generic attached footer read");
    assert_eq!(ids(generic.rows.into_iter().map(|row| row.id)), expected);

    let person = world.made("person.add", json!({ "title": "Alex" }));
    let person_capture = world.made(
        "photo.add",
        json!({
            "blob": format!("{:064x}", 4),
            "size": 4,
            "media_type": "image/png",
            "title": "Contact capture",
            "parent_id": person,
        }),
    );
    let person_library_photo = world.made(
        "photo.add",
        json!({
            "blob": format!("{:064x}", 5),
            "size": 5,
            "media_type": "image/png",
            "title": "Contact library photo",
        }),
    );
    world.ok(
        "edge.add",
        json!({ "from": person, "rel": "attached", "to": person_capture }),
    );
    world.ok(
        "edge.add",
        json!({ "from": person, "rel": "attached", "to": person_library_photo }),
    );
    let people_rows = world
        .reader()
        .run(&entity::ATTACHMENTS, &Args::new().text("id", &person))
        .expect("People attachment footer read");
    assert!(
        people_rows
            .rows
            .iter()
            .any(|row| row.id == person_capture && row.kind == "photo" && row.size == Some(4)),
        "an attachment says its size: {:?}",
        people_rows.rows
    );
    assert_eq!(
        ids(people_rows.rows.into_iter().map(|row| row.id)),
        ids([person_capture, person_library_photo])
    );
}

#[test]
fn attachment_pages_cross_from_homed_files_to_references_without_repeating_any_file() {
    let world = World::new("attachment-pages");
    let person = world.made("person.add", json!({"title":"Pat"}));
    let mut expected = BTreeSet::new();
    for index in 1..=93 {
        let mut input = json!({
            "title":format!("Photo {index}"),
            "blob":format!("{index:064x}"),
            "size":index,
            "media_type":"image/png",
        });
        if index <= 43 {
            input["parent_id"] = json!(person);
        }
        let id = world.made("photo.add", input);
        if index >= 40 {
            world.ok(
                "edge.add",
                json!({"from":person, "rel":"attached", "to":id}),
            );
        }
        expected.insert(id);
    }
    let reader = world.reader();
    let args = Args::new().text("id", &person);
    let page = reader.run(&entity::ATTACHMENTS, &args).expect("first page");
    assert_eq!(page.rows.len(), 40);
    assert!(page.next.is_some());
    let all = reader
        .all(&entity::ATTACHMENTS, &args)
        .expect("the entire footer");
    assert_eq!(all.len(), expected.len());
    assert_eq!(ids(all.into_iter().map(|row| row.id)), expected);
}
