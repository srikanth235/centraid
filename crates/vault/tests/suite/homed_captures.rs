//! A photograph or document captured inside an item is filed with that item (#1214, S12): it is
//! homed in it (`entity.parent_id`), goes to the trash with it and comes back only with it, is no
//! line of the trash on its own, follows the item through a merge, and is never filed in a Locker
//! item or a reading.

use crate::common;

use centraid_vault::model::Kind;
use common::world::World;
use serde_json::json;

fn world(seed: &str) -> World {
    World {
        scratch: common::Scratch::founded_with_blobs(seed).expect("a vault"),
        registry: centraid_vault::commands::Registry::with_system_commands().expect("a registry"),
    }
}

fn bytes(w: &World, seed: &str) -> String {
    let hash = w
        .vault()
        .blobs()
        .expect("a content store")
        .put(seed.as_bytes())
        .expect("stored bytes");
    w.ok("blob.stage", json!({ "hash": hash, "size": seed.len() }));
    hash
}

fn receipt(w: &World, seed: &str, home: &str) -> String {
    w.ok(
        "photo.add",
        json!({ "blob": bytes(w, seed), "media_type": "image/jpeg", "parent_id": home }),
    )["id"]
        .as_str()
        .expect("an id")
        .to_owned()
}

fn parent_of(w: &World, id: &str) -> Option<String> {
    w.one("SELECT parent_id FROM entity WHERE id = ?1", &[id])
}

fn is_library_hidden(w: &World, table: &str, id: &str) -> i64 {
    w.one(
        &format!("SELECT e.parent_id IS NOT NULL AND e.parent_kind <> 'folder' FROM {table} t JOIN entity e ON e.id=t.id WHERE e.id = ?1"),
        &[id],
    )
}

fn trashed_kinds(w: &World, kind: &str, table: &str) -> i64 {
    w.vault()
        .count_kind(&centraid_vault::page::KindCount {
            kind,
            table,
            trashed: true,
            tests: &[],
        })
        .expect("a count")
}

#[test]
fn a_capture_is_homed_in_its_item_and_goes_to_the_trash_and_comes_back_with_it() {
    let w = world("homed_trash");
    let payment = w.bare(Kind::Transaction, "Lunch", None);
    let photo = receipt(&w, "receipt", &payment);
    let scan = w.ok(
        "document.add",
        json!({ "title": "Receipt scan", "blob": bytes(&w, "scan"),
                "media_type": "application/pdf", "parent_id": &payment }),
    )["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    assert_eq!(is_library_hidden(&w, "photo", &photo), 1);
    assert_eq!(is_library_hidden(&w, "document", &scan), 1);
    assert_eq!(parent_of(&w, &photo).as_deref(), Some(payment.as_str()));
    assert_eq!(parent_of(&w, &scan).as_deref(), Some(payment.as_str()));
    assert_eq!(
        w.vault()
            .read(|c| centraid_vault::commands::entity::held_count(c, &payment))
            .expect("a count"),
        2,
        "the confirm names what goes with the payment"
    );
    w.ok("entity.trash", json!({ "id": &payment }));
    for id in [&photo, &scan] {
        assert_eq!(
            w.one::<Option<String>>("SELECT trashed_by FROM entity WHERE id = ?1", &[id]),
            Some(payment.clone()),
            "it went with the payment"
        );
    }
    assert_eq!(
        trashed_kinds(&w, "photo", "photo"),
        0,
        "no line of the trash on its own"
    );
    assert_eq!(trashed_kinds(&w, "document", "document"), 0);
    assert_eq!(trashed_kinds(&w, "transaction", "entity"), 1);
    let refusal = w.refused("entity.restore", json!({ "id": &photo }));
    assert!(
        refusal.contains("Restore “Lunch” from Trash first."),
        "a capture is refused because its holder must be restored first: {refusal}"
    );
    w.ok("entity.restore", json!({ "id": &payment }));
    for id in [&photo, &scan] {
        assert_eq!(
            w.one::<Option<String>>("SELECT deleted_at FROM entity WHERE id = ?1", &[id]),
            None
        );
        assert_eq!(parent_of(&w, id).as_deref(), Some(payment.as_str()));
    }
}

#[test]
fn the_same_bytes_in_the_library_and_in_an_item_are_two_photographs() {
    let w = world("homed_dedupe");
    let payment = w.bare(Kind::Transaction, "Lunch", None);
    let filed = receipt(&w, "same", &payment);
    let library = w.ok(
        "photo.add",
        json!({ "blob": bytes(&w, "same"), "media_type": "image/jpeg" }),
    );
    assert_eq!(library["deduped"], json!(false));
    assert_ne!(library["id"].as_str(), Some(filed.as_str()));
    let again = receipt(&w, "same", &payment);
    assert_eq!(again, filed, "the same capture offered again commits once");
}

#[test]
fn emptying_photos_preserves_a_notes_capture_even_when_both_use_the_same_bytes() {
    let w = world("homed_empty_library");
    let note = w.note("Lunch");
    let filed = receipt(&w, "same", &note);
    let hash = bytes(&w, "same");
    let library = w.ok(
        "photo.add",
        json!({ "blob": hash, "media_type": "image/jpeg" }),
    );
    let store = w.vault().blobs().expect("a content store");
    w.ok("entity.trash", json!({ "ids": [note, library["id"]] }));
    let emptied = w.ok("entity.empty_trash", json!({ "kind": "photo" }));
    assert_eq!(emptied["purged"], 1);
    assert!(store.has(&hash).expect("the note still names the bytes"));
    w.ok("entity.restore", json!({ "id": note }));
    assert_eq!(parent_of(&w, &filed).as_deref(), Some(note.as_str()));
    assert_eq!(
        w.one::<Option<String>>("SELECT deleted_at FROM entity WHERE id = ?1", &[&filed]),
        None
    );

    w.ok("entity.trash", json!({ "id": note }));
    let emptied = w.ok("entity.empty_trash", json!({ "kind": "note" }));
    assert_eq!(emptied["purged"], 2);
    assert!(!store.has(&hash).expect("the last reference is gone"));
}

#[test]
fn a_limited_expiry_pass_reaches_a_capture_only_in_its_owners_scope() {
    let w = world("homed_empty_bounded");
    let note = w.note("Lunch");
    receipt(&w, "bill", &note);
    w.ok("entity.trash", json!({ "id": note }));
    w.scratch.clock.advance_days(29);
    w.note("Later");
    w.scratch.clock.advance_days(2);
    let mut request = json!({ "kind": "photo", "limit": 1, "due_only": true });
    assert_eq!(w.ok("entity.empty_trash", request.clone())["purged"], 0);
    request["kind"] = json!("note");
    let first = w.ok("entity.empty_trash", request.clone());
    assert_eq!(first["purged"], 1);
    assert_eq!(first["more"], true);
    request["after"] = first["next"].clone();
    let last = w.ok("entity.empty_trash", request);
    assert_eq!(last["purged"], 1);
    assert_eq!(last["more"], false);
}

#[test]
fn a_capture_is_never_filed_in_a_locker_item_a_reading_or_a_folder_and_an_item_at_once() {
    let w = world("homed_refused");
    let locker = w.bare(Kind::LockerItem, "Passport", None);
    let note = w.bare(Kind::Note, "N", None);
    let folder = w.container("folder", "F");
    let photo = |home: &str| {
        w.refused(
            "photo.add",
            json!({ "blob": bytes(&w, "x"), "media_type": "image/jpeg", "parent_id": home }),
        )
    };
    assert!(photo(&locker).contains("can’t go inside"));
    assert!(photo(&folder).contains("That photo can’t go inside a folder."));
    let sentence = w.refused(
        "document.add",
        json!({ "title": "D", "blob": bytes(&w, "y"), "media_type": "application/pdf",
                "parent_id": &note, "folder_id": &folder }),
    );
    assert!(sentence.contains("folder_id"), "{sentence}");
    let sentence = w.refused(
        "document.add",
        json!({"title":"Authored", "body_text":"Text", "parent_id":note}),
    );
    assert!(sentence.contains("as a folder"), "{sentence}");
    let in_locker = w.refused(
        "document.add",
        json!({ "title": "D", "blob": bytes(&w, "y"), "media_type": "application/pdf",
                "parent_id": &locker }),
    );
    assert!(
        in_locker.contains("That document can’t go inside a locker item."),
        "{in_locker}"
    );
}

#[test]
fn a_capture_on_a_person_survives_merging_them_and_an_attached_library_photo_is_not_taken() {
    let w = world("homed_merge");
    let (maya, duplicate) = (w.person("Maya"), w.person("Maya R"));
    let capture = receipt(&w, "card", &duplicate);
    let library = w.ok(
        "photo.add",
        json!({ "blob": bytes(&w, "library"), "media_type": "image/jpeg" }),
    )["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    w.ok(
        "edge.add",
        json!({ "from": &duplicate, "rel": "attached", "to": &library }),
    );
    w.ok("person.merge", json!({ "from": &duplicate, "into": &maya }));
    assert_eq!(parent_of(&w, &capture).as_deref(), Some(maya.as_str()));
    assert_eq!(
        w.one::<Option<String>>("SELECT deleted_at FROM entity WHERE id = ?1", &[&capture]),
        None
    );
    assert_eq!(parent_of(&w, &library), None);
    assert_eq!(
        is_library_hidden(&w, "photo", &library),
        0,
        "an attached library photo stays in the library"
    );
    w.ok("entity.trash", json!({ "id": &maya }));
    assert_eq!(
        w.one::<Option<String>>("SELECT deleted_at FROM entity WHERE id = ?1", &[&library]),
        None,
        "a person's delete does not take a photo that is only attached to them"
    );
}

#[test]
fn filing_a_receipt_keeps_it_out_of_the_former_hosts_trash_and_preserves_explicit_links() {
    let w = world("receipt_filing");
    let payment = w.bare(Kind::Transaction, "Lunch", None);
    for explicit in [false, true] {
        let photo = receipt(&w, if explicit { "second" } else { "first" }, &payment);
        if explicit {
            w.ok(
                "edge.add",
                json!({"from":payment,"rel":"attached","to":photo}),
            );
        }
        let attached = || {
            w.one::<bool>(
            "SELECT EXISTS(SELECT 1 FROM edge WHERE from_id=?1 AND rel='attached' AND to_id=?2)",
            &[&payment,&photo],
        )
        };
        w.ok("entity.move", json!({"id":photo, "parent_id":null}));
        assert!(attached());
        assert_eq!(is_library_hidden(&w, "photo", &photo), 0);
        w.ok("entity.trash", json!({"id":payment}));
        assert!(w.one::<bool>(
            "SELECT deleted_at IS NULL FROM entity WHERE id=?1",
            &[&photo]
        ));
        w.ok("entity.restore", json!({"id":payment}));
        w.ok("entity.move", json!({"id":photo, "parent_id":payment}));
        assert_eq!(attached(), explicit);
    }
}
