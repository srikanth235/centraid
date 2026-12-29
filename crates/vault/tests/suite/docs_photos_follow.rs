//! The two followed stores of Docs and Photos on the engine with the product's own maps
//! (#1214): a picked folder of files (`files`, filling a folder of the vault) and the camera roll
//! (`camera_roll`, with tombstones). The engine's rules are proved with test maps in the
//! `follow_*.rs` files; here the maps of `document::FILES` and `photo::ROLL` carry them.

use crate::common;

use centraid_vault::commands::follow::{SYSTEMS, differences};
use centraid_vault::index::viewport;
use common::world::World;
use serde_json::{Value, json};

fn world(seed: &str) -> World {
    World {
        scratch: common::Scratch::founded_with_blobs(seed).expect("a vault"),
        registry: centraid_vault::commands::Registry::with_system_commands().expect("a registry"),
    }
}

fn id_of(value: &Value) -> String {
    value["id"].as_str().expect("an id").to_owned()
}

fn folder(w: &World, title: &str) -> String {
    id_of(&w.ok(
        "container.create",
        json!({ "kind": "folder", "title": title }),
    ))
}

fn trashed(w: &World, id: &str) -> bool {
    w.one::<Option<String>>("SELECT deleted_at FROM entity WHERE id = ?1", &[id])
        .is_some()
}

fn entity_of(w: &World, external: &str) -> String {
    w.one(
        "SELECT entity_id FROM source WHERE external_id = ?1",
        &[external],
    )
}

fn hash(seed: &str) -> String {
    centraid_vault::blob::content_digest(seed.as_bytes())
}

#[test]
fn the_product_registers_both_maps_and_the_lookups_name_what_they_fill_and_yield() {
    let systems: Vec<&str> = SYSTEMS.iter().map(|map| map.system).collect();
    assert!(systems.contains(&"files") && systems.contains(&"camera_roll"));
    let w = world("dpf_registered");
    assert_eq!(
        w.one::<String>(
            "SELECT fills_kind FROM origin_system WHERE code = 'files'",
            &[]
        ),
        "folder"
    );
    assert_eq!(
        w.one::<i64>(
            "SELECT COUNT(*) FROM source_shape WHERE system = 'camera_roll' AND entity_kind = 'photo'",
            &[]
        ),
        1
    );
    // The product commands are registered; the separate test below exercises the source-shape gate.
    for command in ["follow.files", "follow.camera_roll"] {
        assert!(w.registry.names().contains(&command), "{command}");
    }
}

// ---------------------------------------------------------------------------------------------
// Files
// ---------------------------------------------------------------------------------------------

fn files(w: &World, folder: &str, complete: bool, records: Vec<Value>) -> Value {
    let records = records
        .into_iter()
        .map(|mut record| {
            if let Some(bytes) = record
                .as_object_mut()
                .expect("a record")
                .remove("fixture_bytes")
            {
                let bytes = bytes.as_str().expect("fixture bytes");
                w.vault()
                    .blobs()
                    .expect("a content store")
                    .put(bytes.as_bytes())
                    .expect("stored file bytes");
            }
            record
        })
        .collect::<Vec<_>>();
    w.ok(
        "follow.files",
        json!({ "origin": { "ref": "/Documents/Taxes", "label": "Taxes", "fills": folder,
                             "device_id": "phone-a" },
                 "records": records, "complete": complete }),
    )
}

fn file(path: &str, title: &str, seed: &str) -> Value {
    json!({ "external_id": path, "device_id": "phone-a", "size": seed.len(),
        "fixture_bytes": seed, "fields": {
        "title": title, "blob": hash(seed), "media_type": "application/pdf",
        "stat": format!("{}:1", seed.len()) } })
}

#[test]
fn a_followed_folder_fills_its_folder_and_a_changed_file_is_a_new_version() {
    let w = world("dpf_files");
    let taxes = folder(&w, "Taxes");
    let first = files(
        &w,
        &taxes,
        true,
        vec![
            file("/a.pdf", "a.pdf", "a v1"),
            file("/b.pdf", "b.pdf", "b v1"),
        ],
    );
    assert_eq!(first["added"], json!(2));
    let a = entity_of(&w, "/a.pdf");
    assert_eq!(
        w.one::<String>("SELECT parent_id FROM entity WHERE id = ?1", &[&a]),
        taxes,
        "the file sits in the folder the follow fills"
    );
    // Nothing the member typed is claimed as an arrival: a followed file is a source's.
    assert_eq!(
        w.one::<Option<String>>("SELECT arrived_via FROM entity WHERE id = ?1", &[&a]),
        None
    );
    // The file changed on the phone: its old bytes are an earlier version, kept by their slot.
    let v1 = w.one::<String>("SELECT blob FROM document WHERE id = ?1", &[&a]);
    let second = files(
        &w,
        &taxes,
        true,
        vec![
            file("/a.pdf", "a.pdf", "a v2"),
            file("/b.pdf", "b.pdf", "b v1"),
        ],
    );
    assert_eq!(
        (second["updated"].clone(), second["unchanged"].clone()),
        (json!(1), json!(1))
    );
    assert_eq!(
        w.one::<String>(
            "SELECT rb.slot FROM revision_blob rb WHERE rb.entity_id = ?1 AND rb.blob = ?2",
            &[&a, &v1]
        ),
        "blob"
    );
    assert_eq!(
        w.one::<String>(
            "SELECT r.actor FROM revision r JOIN revision_blob rb
               ON rb.entity_id = r.entity_id AND rb.seq = r.seq
              WHERE rb.blob = ?1",
            &[&v1]
        ),
        "store",
        "a pass commits as the store"
    );
    // The phone's pre-check is in the statement and is never mistaken for an edit.
    assert_eq!(
        w.one::<String>(
            "SELECT json_extract(stated, '$.stat') FROM source WHERE external_id = '/a.pdf'",
            &[]
        ),
        "4:1"
    );
    assert!(
        w.vault()
            .read(|c| differences(c, &a))
            .expect("a read")
            .is_empty()
    );
    // The member replaced b by hand: the phone's next word does not undo it.
    let b = entity_of(&w, "/b.pdf");
    let mine = hash("b mine");
    w.vault()
        .blobs()
        .expect("a content store")
        .put(b"b mine")
        .expect("stored member replacement bytes");
    w.ok("blob.stage", json!({ "hash": mine, "size": 6 }));
    w.ok("document.replace", json!({ "id": b, "blob": mine }));
    files(
        &w,
        &taxes,
        true,
        vec![
            file("/a.pdf", "a.pdf", "a v2"),
            file("/b.pdf", "b.pdf", "b v2"),
        ],
    );
    assert_eq!(
        w.one::<String>("SELECT blob FROM document WHERE id = ?1", &[&b]),
        mine
    );
}

#[test]
fn a_member_rename_is_kept_and_what_the_phone_said_stays_readable() {
    let w = world("dpf_rename");
    let taxes = folder(&w, "Taxes");
    files(&w, &taxes, true, vec![file("/a.pdf", "a.pdf", "v1")]);
    let a = entity_of(&w, "/a.pdf");
    w.ok(
        "entity.retitle",
        json!({ "id": a, "title": "Taxes 2025.pdf" }),
    );
    let said = w.vault().read(|c| differences(c, &a)).expect("a read");
    assert_eq!(said.len(), 1);
    assert_eq!(said[0].field, "title");
    files(&w, &taxes, true, vec![file("/a.pdf", "b.pdf", "v1")]);
    assert_eq!(
        w.one::<String>("SELECT title FROM entity WHERE id = ?1", &[&a]),
        "Taxes 2025.pdf",
        "the member's name stands"
    );
    // Taking the phone's word brings it back, and it follows the next pass again.
    w.ok(
        "follow.take_stated",
        json!({ "entity": a, "field": "title" }),
    );
    assert_eq!(
        w.one::<String>("SELECT title FROM entity WHERE id = ?1", &[&a]),
        "b.pdf"
    );
    files(&w, &taxes, true, vec![file("/a.pdf", "c.pdf", "v1")]);
    assert_eq!(
        w.one::<String>("SELECT title FROM entity WHERE id = ?1", &[&a]),
        "c.pdf"
    );
}

#[test]
fn a_followed_file_takes_new_bytes_but_keeps_its_local_name_after_a_partial_walk() {
    let w = world("partial_rename");
    let taxes = folder(&w, "Taxes");
    let path = "/return.pdf";
    files(&w, &taxes, true, vec![file(path, "Original.pdf", "first")]);
    let id = entity_of(&w, path);
    w.ok(
        "entity.retitle",
        json!({ "id": id, "title": "My return.pdf" }),
    );
    files(&w, &taxes, false, Vec::new());
    assert!(!trashed(&w, &id));
    for bytes in ["second", "third", "third"] {
        files(&w, &taxes, true, vec![file(path, "Revised.pdf", bytes)]);
        assert_eq!(entity_of(&w, path), id);
        assert_eq!(
            w.one::<String>("SELECT title FROM entity WHERE id = ?1", &[&id]),
            "My return.pdf"
        );
        assert_eq!(
            w.one::<String>("SELECT blob FROM document WHERE id = ?1", &[&id]),
            hash(bytes)
        );
    }
    w.ok(
        "follow.take_stated",
        json!({ "entity": id, "field": "title" }),
    );
    assert_eq!(
        w.one::<String>("SELECT title FROM entity WHERE id = ?1", &[&id]),
        "Revised.pdf"
    );
}

#[test]
fn a_file_gone_from_the_phone_goes_to_the_trash_and_comes_back_with_it() {
    let w = world("dpf_gone");
    let taxes = folder(&w, "Taxes");
    files(
        &w,
        &taxes,
        true,
        vec![file("/a.pdf", "a.pdf", "a"), file("/b.pdf", "b.pdf", "b")],
    );
    let (a, b) = (entity_of(&w, "/a.pdf"), entity_of(&w, "/b.pdf"));
    // b was edited by the member; a was not.
    w.ok("entity.retitle", json!({ "id": b, "title": "Mine" }));
    let gone = files(&w, &taxes, true, vec![]);
    assert_eq!(
        (gone["trashed"].clone(), gone["forgotten"].clone()),
        (json!(1), json!(1))
    );
    assert!(trashed(&w, &a));
    assert!(
        !trashed(&w, &b),
        "an edited file is kept and its source forgotten"
    );
    // The file comes back: the follower's own trash is undone.
    let back = files(&w, &taxes, true, vec![file("/a.pdf", "a.pdf", "a")]);
    assert_eq!(back["restored"], json!(1));
    assert!(!trashed(&w, &a));
    // What the member trashed stays trashed whatever the phone says.
    w.ok("entity.trash", json!({ "id": a }));
    files(&w, &taxes, true, vec![file("/a.pdf", "a.pdf", "a")]);
    assert!(trashed(&w, &a));
    assert_eq!(
        w.one::<i64>("SELECT COUNT(*) FROM entity WHERE kind = 'document'", &[]),
        2
    );
}

#[test]
fn an_explicitly_gone_files_subset_settles_only_those_ids_on_content_pages() {
    let w = world("dpf_explicit_gone");
    let taxes = folder(&w, "Taxes");
    files(
        &w,
        &taxes,
        true,
        vec![file("/a.pdf", "a.pdf", "a"), file("/b.pdf", "b.pdf", "b")],
    );
    let (a, b) = (entity_of(&w, "/a.pdf"), entity_of(&w, "/b.pdf"));
    w.ok("entity.retitle", json!({ "id": b, "title": "Mine" }));

    let result = w.ok(
        "follow.files",
        json!({
            "origin": { "ref": "/Documents/Taxes", "label": "Taxes", "fills": taxes,
                        "device_id": "phone-a" },
            "records": [],
            "complete": false,
            "gone": ["/a.pdf", "/b.pdf"]
        }),
    );
    assert_eq!(result["trashed"], json!(1));
    assert_eq!(result["forgotten"], json!(1));
    assert!(trashed(&w, &a), "untouched explicitly gone file is trashed");
    assert!(
        !trashed(&w, &b),
        "member-edited explicitly gone file is kept"
    );
    assert_eq!(
        w.one::<i64>(
            "SELECT COUNT(*) FROM source WHERE external_id = '/b.pdf'",
            &[]
        ),
        0,
        "edited file's source link is forgotten"
    );
}

#[test]
fn incomplete_files_content_page_without_explicit_gone_does_not_settle_absence() {
    let w = world("dpf_incomplete_content");
    let taxes = folder(&w, "Taxes");
    files(&w, &taxes, true, vec![file("/a.pdf", "a.pdf", "a")]);
    let a = entity_of(&w, "/a.pdf");
    let result = files(&w, &taxes, false, vec![]);
    assert_eq!(result["trashed"], json!(0));
    assert_eq!(result["forgotten"], json!(0));
    assert!(!trashed(&w, &a));
}

#[test]
fn a_followed_file_claims_its_bytes_in_the_command_and_a_read_that_lost_most_is_doubted() {
    let w = world("dpf_claim");
    let taxes = folder(&w, "Taxes");
    let unsized_record = json!({ "external_id": "/a.pdf", "device_id": "phone-a", "fields": {
        "title": "a.pdf", "blob": hash("never staged"), "media_type": "application/pdf" } });
    let origin = json!({ "ref": "/Documents/Taxes", "label": "Taxes", "fills": taxes,
                          "device_id": "phone-a" });
    // Without a size the pass cannot claim the bytes; with one it does, in its own commit.
    let sentence = w.refused(
        "follow.files",
        json!({ "origin": origin, "records": [unsized_record.clone()], "complete": true }),
    );
    assert!(sentence.contains("how large"), "{sentence}");
    let mut sized = unsized_record;
    sized["size"] = json!(25);
    sized["external_id"] = json!("/sized.pdf");
    sized["fields"]["blob"] = json!(hash("sized"));
    w.ok(
        "follow.files",
        json!({ "origin": origin, "records": [sized], "complete": false }),
    );
    assert_eq!(
        w.one::<i64>("SELECT size FROM blob WHERE hash = ?1", &[&hash("sized")]),
        25
    );
    // Six files read, then a complete read of one: five lost of six is a glitch, not a delete.
    let many: Vec<Value> = (0..6)
        .map(|i| {
            file(
                &format!("/{i}.pdf"),
                &format!("{i}.pdf"),
                &format!("file {i}"),
            )
        })
        .collect();
    files(&w, &taxes, false, many);
    let tally = files(&w, &taxes, true, vec![file("/0.pdf", "0.pdf", "file 0")]);
    assert_eq!(
        (tally["trashed"].as_i64(), tally["doubted"].as_i64()),
        (Some(0), Some(6)),
        "{tally}"
    );
}

// ---------------------------------------------------------------------------------------------
// The camera roll
// ---------------------------------------------------------------------------------------------

fn roll(w: &World, cursor: Option<&str>, complete: bool, records: Vec<Value>) -> Value {
    let mut origin =
        json!({ "ref": "camera-roll", "label": "Camera roll", "device_id": "phone-a" });
    if let Some(cursor) = cursor {
        origin["cursor"] = json!(cursor);
    }
    let records = records
        .into_iter()
        .map(|mut record| {
            let object = record.as_object_mut().expect("a record");
            if let Some(bytes) = object.remove("fixture_bytes") {
                let bytes = bytes.as_str().expect("fixture bytes");
                w.vault()
                    .blobs()
                    .expect("a content store")
                    .put(bytes.as_bytes())
                    .expect("stored photo bytes");
            }
            if let Some(fields) = object.get("fields").and_then(Value::as_object)
                && let Some(motion) = fields.get("motion_blob").and_then(Value::as_str)
                && motion == hash("clip")
            {
                w.vault()
                    .blobs()
                    .expect("a content store")
                    .put(b"clip")
                    .expect("stored motion bytes");
            }
            record
        })
        .collect::<Vec<_>>();
    w.ok(
        "follow.camera_roll",
        json!({ "origin": origin, "records": records, "complete": complete }),
    )
}

fn shot(local: &str, seed: &str, extra: Value) -> Value {
    let mut fields = json!({ "blob": hash(seed), "media_type": "image/jpeg",
                              "taken_at": "2025-07-01T10:00:00.000Z", "lat": 48.8584, "lon": 2.2945 });
    for (key, value) in extra.as_object().expect("an object") {
        fields[key] = value.clone();
    }
    json!({ "external_id": local, "device_id": "phone-a", "size": seed.len(),
        "fixture_bytes": seed, "fields": fields })
}

#[test]
fn creation_location_never_fills_missing_camera_roll_coordinates() {
    let w = world("creation-place-follow");
    let tally = roll(
        &w,
        Some("k|0"),
        false,
        vec![shot("L0", "outside", json!({"lat":null,"lon":null}))],
    );
    assert_eq!(tally["added"], json!(1));
    let id = w.one::<String>(
        "SELECT entity_id FROM source WHERE system='camera_roll'",
        &[],
    );
    let point = centraid_vault::creation_place::CreationPlace {
        lat_e2: 3800,
        lon_e2: -900,
    };
    assert!(
        !w.vault()
            .set_creation_place(&id, Some(point))
            .unwrap()
            .value
    );
    assert_eq!(w.one::<i64>("SELECT COUNT(*) FROM creation_place", &[]), 0);
}

#[test]
fn a_roll_pass_adds_photographs_that_are_a_stores_with_no_place_and_a_point_on_the_map() {
    let w = world("dpf_roll");
    let tally = roll(
        &w,
        Some("k|2"),
        false,
        vec![
            shot("L1", "one", json!({})),
            shot(
                "L2",
                "two",
                json!({ "media_type": "video/mp4", "duration_s": 4.0, "lat": null, "lon": null }),
            ),
            shot(
                "L3",
                "three",
                json!({ "motion_blob": hash("clip"), "motion_size": 4,
                                         "motion_duration_s": 1.5, "exif": { "make": "X" } }),
            ),
        ],
    );
    assert_eq!(tally["added"], json!(3));
    assert_eq!(
        w.one::<String>(
            "SELECT cursor FROM origin WHERE system = 'camera_roll'",
            &[]
        ),
        "k|2"
    );
    let (one, two, three) = (
        entity_of(&w, "L1"),
        entity_of(&w, "L2"),
        entity_of(&w, "L3"),
    );
    // A followed photograph is a source's, not an arrival; the form follows the bytes.
    assert_eq!(
        w.one::<Option<String>>("SELECT arrived_via FROM entity WHERE id = ?1", &[&one]),
        None
    );
    assert_eq!(
        w.one::<String>("SELECT form FROM photo WHERE id = ?1", &[&two]),
        "video"
    );
    // The clip is claimed at its size and kept; the capture metadata is one JSON text.
    assert_eq!(
        w.one::<i64>("SELECT size FROM blob WHERE hash = ?1", &[&hash("clip")]),
        4
    );
    assert_eq!(
        w.one::<String>("SELECT motion_blob FROM photo WHERE id = ?1", &[&three]),
        hash("clip")
    );
    assert!(
        w.one::<String>("SELECT exif FROM photo WHERE id = ?1", &[&three])
            .contains("make")
    );
    // Where it was taken is on the map; nothing made a place.
    assert_eq!(w.one::<i64>("SELECT COUNT(*) FROM place", &[]), 0);
    let points = w
        .vault()
        .read(|c| viewport(c, -180.0, 180.0, -90.0, 90.0, 100))
        .expect("a viewport");
    assert_eq!(
        points
            .iter()
            .filter(|p| p.id == one || p.id == three)
            .count(),
        2
    );
    assert!(!points.iter().any(|p| p.id == two));
    // A record that is not a picture, or says nothing of its bytes, is counted refused.
    let refused = roll(
        &w,
        None,
        false,
        vec![shot("S1", "song", json!({ "media_type": "audio/mpeg" }))],
    );
    assert_eq!(refused["added"], json!(0));
    assert_eq!(w.one::<i64>("SELECT COUNT(*) FROM photo", &[]), 3);
}

#[test]
fn a_trashed_photograph_stays_trashed_and_a_purged_one_is_never_added_again() {
    let w = world("dpf_tombstones");
    roll(
        &w,
        None,
        true,
        vec![shot("L1", "one", json!({})), shot("L2", "two", json!({}))],
    );
    let (one, two) = (entity_of(&w, "L1"), entity_of(&w, "L2"));
    // The member trashes one: a rescan leaves it where it is.
    w.ok("entity.trash", json!({ "id": one }));
    let rescan = roll(
        &w,
        None,
        true,
        vec![shot("L1", "one", json!({})), shot("L2", "two", json!({}))],
    );
    assert_eq!(rescan["added"], json!(0));
    assert!(trashed(&w, &one), "a rescan is not a restore");
    // The member purges the other: its source is a tombstone, and the same record adds nothing.
    w.ok("entity.trash", json!({ "id": two }));
    w.ok("entity.purge", json!({ "id": two }));
    assert_eq!(
        w.one::<Option<String>>("SELECT entity_id FROM source WHERE external_id = 'L2'", &[]),
        None,
        "the source stays as a tombstone"
    );
    let rescan = roll(
        &w,
        None,
        true,
        vec![shot("L1", "one", json!({})), shot("L2", "two", json!({}))],
    );
    assert_eq!(rescan["added"], json!(0));
    assert_eq!(w.one::<i64>("SELECT COUNT(*) FROM photo", &[]), 1);
    // The phone deleting its photograph is the vault's to keep: a complete page that does not list it
    // says nothing, the platform's deletion signal marks it and nothing is trashed.
    let w2 = world("dpf_kept");
    roll(&w2, None, true, vec![shot("L1", "one", json!({}))]);
    let kept = entity_of(&w2, "L1");
    let page = roll(&w2, None, true, vec![]);
    assert_eq!(
        page["forgotten"],
        json!(0),
        "a complete page proves no absence"
    );
    let gone = gone_list(&w2, &["L1"]);
    assert_eq!(gone["forgotten"], json!(1));
    assert!(!trashed(&w2, &kept), "the vault outlives the phone's roll");
    assert_eq!(
        w2.one::<i64>("SELECT COUNT(*) FROM source WHERE gone_at IS NOT NULL", &[]),
        1,
        "the source stays, marked gone from the roll"
    );
}

fn gone_list(w: &World, ids: &[&str]) -> Value {
    w.ok(
        "follow.camera_roll",
        json!({
            "origin": { "ref": "camera-roll", "label": "Camera roll", "device_id": "phone-a" },
            "records": [],
            "gone": ids,
            "complete": false
        }),
    )
}

fn marked(w: &World) -> i64 {
    w.one::<i64>("SELECT COUNT(*) FROM source WHERE gone_at IS NOT NULL", &[])
}

#[test]
fn a_photo_the_platform_says_was_deleted_is_marked_once_and_a_read_that_lists_it_again_clears_the_mark()
 {
    let w = world("dpf_mark_clear");
    roll(
        &w,
        None,
        true,
        vec![shot("L1", "one", json!({})), shot("L2", "two", json!({}))],
    );
    let gone = gone_list(&w, &["L1"]);
    assert_eq!(gone["forgotten"], json!(1), "{gone}");
    assert_eq!(marked(&w), 1);
    let one = entity_of(&w, "L1");
    assert!(!trashed(&w, &one), "marking trashes nothing");

    let again = gone_list(&w, &["L1"]);
    assert_eq!(again["forgotten"], json!(0), "a mark is written once");
    assert_eq!(marked(&w), 1);

    roll(&w, None, false, vec![shot("L1", "one", json!({}))]);
    assert_eq!(marked(&w), 0, "the photo is in the roll again");
}

#[test]
fn a_walk_that_does_not_list_a_photo_marks_nothing_however_complete_it_calls_itself() {
    let w = world("dpf_mark_walk");
    let many: Vec<Value> = (0..12)
        .map(|n| shot(&format!("L{n}"), &format!("seed{n}"), json!({})))
        .collect();
    roll(&w, None, true, many.clone());
    roll(&w, None, false, vec![many[0].clone()]);
    roll(&w, None, true, vec![many[0].clone()]);
    roll(&w, None, true, many[..10].to_vec());
    assert_eq!(marked(&w), 0, "absent from a cursor walk is not deleted");
}

#[test]
fn what_the_phone_says_it_deleted_is_marked_and_a_trashed_photo_keeps_its_mark_and_stays_trashed() {
    let w = world("dpf_mark_gone_list");
    roll(
        &w,
        None,
        false,
        vec![shot("L1", "one", json!({})), shot("L2", "two", json!({}))],
    );
    let two = entity_of(&w, "L2");
    w.ok("entity.trash", json!({ "id": two }));
    let delta = w.ok(
        "follow.camera_roll",
        json!({
            "origin": { "ref": "camera-roll", "label": "Camera roll", "device_id": "phone-a" },
            "records": [],
            "gone": ["L1", "L2"],
            "complete": false
        }),
    );
    assert_eq!(delta["forgotten"], json!(2), "{delta}");
    assert_eq!(marked(&w), 2);
    assert!(trashed(&w, &two));
    // The photo reappears in the roll: the mark clears and the member's trash stands.
    roll(&w, None, false, vec![shot("L2", "two", json!({}))]);
    assert_eq!(marked(&w), 1);
    assert!(trashed(&w, &two), "a pass is not a restore");
}

#[test]
fn what_the_member_corrected_stands_and_the_files_facts_never_change() {
    let w = world("dpf_roll_merge");
    roll(
        &w,
        None,
        true,
        vec![shot("L1", "one", json!({ "burst": "b1" }))],
    );
    let id = entity_of(&w, "L1");
    // The member corrects where it was taken; the phone's next word does not undo it.
    w.ok("photo.edit", json!({ "id": id, "lat": 10.0, "lon": 20.0 }));
    roll(
        &w,
        None,
        true,
        vec![shot(
            "L1",
            "one",
            json!({ "lat": 1.0, "lon": 2.0, "taken_at": "2025-07-02T10:00:00.000Z",
                                         "width": 4000, "burst": "b2" }),
        )],
    );
    assert_eq!(
        w.one::<f64>("SELECT lat FROM photo WHERE id = ?1", &[&id]),
        10.0
    );
    assert_eq!(
        w.one::<String>("SELECT taken_at FROM photo WHERE id = ?1", &[&id]),
        "2025-07-02T10:00:00.000Z",
        "what the member did not touch follows the phone"
    );
    assert_eq!(
        w.one::<Option<i64>>("SELECT width FROM photo WHERE id = ?1", &[&id]),
        None,
        "the file's own facts are written once"
    );
    assert_eq!(
        w.one::<String>(
            "SELECT actor FROM revision WHERE entity_id = ?1 ORDER BY seq DESC LIMIT 1",
            &[&id]
        ),
        "store"
    );
}

#[test]
fn a_stopped_roll_keeps_every_photograph_and_one_picked_is_a_different_thing() {
    let w = world("dpf_stop");
    roll(&w, Some("k|1"), false, vec![shot("L1", "one", json!({}))]);
    let stopped = w.ok(
        "follow.stop",
        json!({ "system": "camera_roll", "ref": "camera-roll" }),
    );
    assert_eq!(stopped["stopped"], json!(true));
    assert_eq!(w.one::<i64>("SELECT COUNT(*) FROM photo", &[]), 1);
    // The same bytes picked by hand are an arrival and make no origin of their own.
    let picked = w.ok(
        "photo.add",
        json!({ "blob": hash("one"), "media_type": "image/jpeg", "arrived_via": "picker",
                 "arrived_label": "IMG_1.jpg", "size": 3 }),
    );
    assert_eq!(
        picked["deduped"],
        json!(true),
        "the bytes are already a photograph"
    );
    assert_eq!(w.one::<i64>("SELECT COUNT(*) FROM origin", &[]), 1);
}

#[test]
fn cross_device_photo_matches_by_blob_and_fallback_taken_dims_without_duplicating() {
    let w = world("dpf_photo_xdev");
    roll(
        &w,
        None,
        true,
        vec![
            shot("A1", "exact-raw", json!({ "width": 3000, "height": 2000 })),
            shot(
                "A2",
                "orig-before-edit",
                json!({ "taken_at": "2025-07-02T11:22:33.000Z", "width": 4032, "height": 3024 }),
            ),
        ],
    );
    assert_eq!(w.one::<i64>("SELECT COUNT(*) FROM photo", &[]), 2);
    let a1_id = entity_of(&w, "A1");
    let a2_id = entity_of(&w, "A2");

    // Replacement phone has exact A1 bytes AND an edited A2 (different blob, same taken_at/width/height).
    let store = w.vault().blobs().expect("store");
    let exact_bytes = "exact-raw";
    let edited_bytes = "recompressed-edit-after-switch";
    let _ = store.put(exact_bytes.as_bytes()).expect("put exact");
    let edited_blob = store.put(edited_bytes.as_bytes()).expect("put edited");
    let tally = w.ok(
        "follow.camera_roll",
        json!({
            "origin": { "ref": "camera-roll", "label": "Camera roll", "device_id": "phone-b" },
            "records": [
                {
                    "external_id": "B1",
                    "device_id": "phone-b",
                    "size": exact_bytes.len(),
                    "fields": {
                        "blob": hash(exact_bytes),
                        "media_type": "image/jpeg",
                        "taken_at": "2025-07-01T10:00:00.000Z",
                        "width": 3000,
                        "height": 2000
                    }
                },
                {
                    "external_id": "B2",
                    "device_id": "phone-b",
                    "size": edited_bytes.len(),
                    "fields": {
                        "blob": edited_blob,
                        "media_type": "image/jpeg",
                        "taken_at": "2025-07-02T11:22:33.000Z",
                        "width": 4032,
                        "height": 3024
                    }
                }
            ],
            "complete": true
        }),
    );
    assert_eq!(tally["matched"], json!(2));
    assert_eq!(tally["added"], json!(0));
    assert_eq!(w.one::<i64>("SELECT COUNT(*) FROM photo", &[]), 2);
    assert_eq!(entity_of(&w, "B1"), a1_id);
    assert_eq!(entity_of(&w, "B2"), a2_id);
}

#[test]
fn cross_device_photo_fallback_refuses_a_burst_with_the_same_dimensions() {
    let w = world("dpf_burst");
    let dimensions = json!({ "width": 4032, "height": 3024 });
    roll(
        &w,
        None,
        true,
        vec![
            shot("A1", "frame-one", dimensions.clone()),
            shot("A2", "frame-two", dimensions.clone()),
        ],
    );
    let mut edited = shot("B1", "edited", dimensions);
    edited
        .as_object_mut()
        .expect("a record")
        .remove("fixture_bytes");
    edited["device_id"] = json!("phone-b");
    w.vault()
        .blobs()
        .expect("store")
        .put(b"edited")
        .expect("put edited");
    let tally = w.ok(
        "follow.camera_roll",
        json!({
            "origin": { "ref": "camera-roll", "label": "Camera roll", "device_id": "phone-b" },
            "records": [edited],
            "complete": true,
        }),
    );
    assert_eq!(tally["matched"], json!(0));
    assert_eq!(tally["added"], json!(1));
    assert_eq!(w.one::<i64>("SELECT COUNT(*) FROM photo", &[]), 3);
}

#[test]
fn follow_files_sniffs_media_type_and_preserves_original_name() {
    let w = world("dpf_files_sniff");
    let folder_id = folder(&w, "Inbox");
    let png_magic = "\u{0089}PNG\r\n\u{001a}\nrawpng";
    // Write raw invalid-UTF8 PNG bytes directly into store rather than through &str helper.
    let raw = b"\x89PNG\r\n\x1a\nfollowed-scan";
    let blob = w.vault().blobs().expect("store").put(raw).expect("put");
    let _ = png_magic;
    let tally = w.ok(
        "follow.files",
        json!({
            "origin": { "ref": "/Documents/Inbox", "label": "Inbox", "fills": folder_id,
                        "device_id": "phone-a" },
            "records": [{
                "external_id": "/Documents/Inbox/receipt.bin",
                "device_id": "phone-a",
                "size": raw.len(),
                "fields": {
                    "title": "receipt.bin",
                    "blob": blob,
                    "media_type": "application/octet-stream",
                    "stat": format!("{}:1", raw.len())
                }
            }],
            "complete": true
        }),
    );
    assert_eq!(tally["added"], json!(1));
    let id = entity_of(&w, "/Documents/Inbox/receipt.bin");
    assert_eq!(
        w.one::<String>("SELECT media_type FROM document WHERE id = ?1", &[&id]),
        "image/png"
    );
    assert_eq!(
        w.one::<Option<String>>("SELECT original_name FROM document WHERE id = ?1", &[&id])
            .as_deref(),
        Some("receipt.bin")
    );
}

#[test]
fn camera_roll_supports_companion_blob_and_caption() {
    let w = world("dpf_roll_companion_caption");
    let store = w.vault().blobs().expect("store");
    let companion_bytes = b"jpeg-companion-for-raw";
    let companion_hash = store.put(companion_bytes).expect("put companion");
    let other_companion = store.put(b"other-companion").expect("put other");

    let tally = roll(
        &w,
        None,
        false,
        vec![
            shot(
                "RAW1",
                "raw-primary",
                json!({
                    "media_type": "image/x-adobe-dng",
                    "companion_blob": companion_hash,
                    "companion_size": companion_bytes.len(),
                    "companion_media_type": "image/jpeg",
                    "caption": "  Mountain sunrise  "
                }),
            ),
            shot(
                "BAD_COMP",
                "raw-bad",
                json!({
                    "media_type": "image/x-adobe-dng",
                    "companion_blob": companion_hash
                }),
            ),
        ],
    );
    assert_eq!(tally["added"], json!(1));
    assert_eq!(tally["refused"], json!(1));

    let raw_id = entity_of(&w, "RAW1");
    assert_eq!(
        w.one::<Option<String>>("SELECT companion_blob FROM photo WHERE id = ?1", &[&raw_id])
            .as_deref(),
        Some(companion_hash.as_str())
    );
    assert_eq!(
        w.one::<Option<String>>(
            "SELECT companion_media_type FROM photo WHERE id = ?1",
            &[&raw_id]
        )
        .as_deref(),
        Some("image/jpeg")
    );
    assert_eq!(
        w.one::<String>("SELECT title FROM entity WHERE id = ?1", &[&raw_id]),
        "Mountain sunrise"
    );

    // companion_blob/media_type are fixed; caption updates title while untouched by member.
    roll(
        &w,
        None,
        false,
        vec![shot(
            "RAW1",
            "raw-primary",
            json!({
                "media_type": "image/x-adobe-dng",
                "companion_blob": other_companion,
                "companion_size": b"other-companion".len(),
                "companion_media_type": "image/heic",
                "caption": "Alpine dawn"
            }),
        )],
    );
    assert_eq!(
        w.one::<Option<String>>("SELECT companion_blob FROM photo WHERE id = ?1", &[&raw_id])
            .as_deref(),
        Some(companion_hash.as_str()),
        "companion_blob is immutable"
    );
    assert_eq!(
        w.one::<String>("SELECT title FROM entity WHERE id = ?1", &[&raw_id]),
        "Alpine dawn"
    );

    // Member edit of caption stands; take_stated restores phone's caption.
    w.ok(
        "entity.retitle",
        json!({ "id": raw_id, "title": "My own caption" }),
    );
    roll(
        &w,
        None,
        false,
        vec![shot(
            "RAW1",
            "raw-primary",
            json!({
                "media_type": "image/x-adobe-dng",
                "companion_blob": companion_hash,
                "companion_media_type": "image/jpeg",
                "caption": "Phone updated caption"
            }),
        )],
    );
    assert_eq!(
        w.one::<String>("SELECT title FROM entity WHERE id = ?1", &[&raw_id]),
        "My own caption"
    );
    w.ok(
        "follow.take_stated",
        json!({ "entity": raw_id, "field": "title" }),
    );
    assert_eq!(
        w.one::<String>("SELECT title FROM entity WHERE id = ?1", &[&raw_id]),
        "Phone updated caption"
    );
}

#[test]
fn camera_roll_merges_starred_hidden_and_albums_with_member_precedence() {
    let w = world("dpf_roll_children");
    roll(
        &w,
        None,
        false,
        vec![shot(
            "P1",
            "photo-children",
            json!({
                "starred": true,
                "hidden": true,
                "albums": ["Summer", "Trips"]
            }),
        )],
    );
    let id = entity_of(&w, "P1");
    assert!(
        w.one::<Option<String>>("SELECT starred_at FROM entity WHERE id = ?1", &[&id])
            .is_some()
    );
    assert!(
        w.one::<Option<String>>("SELECT archived_at FROM entity WHERE id = ?1", &[&id])
            .is_some()
    );
    assert_eq!(
        w.strings(
            "SELECT e.title FROM edge x JOIN grouping c ON c.id = x.from_id JOIN entity e ON e.id = c.id
              WHERE x.rel = 'contains' AND x.to_id = ?1 AND c.kind = 'album' AND e.deleted_at IS NULL
              ORDER BY e.title",
            &[&id]
        ),
        vec!["Summer", "Trips"]
    );

    // Member unstars, unhides, removes from Summer, and adds to Best.
    w.ok("flag.clear", json!({ "id": id, "flag": "starred" }));
    w.ok("flag.clear", json!({ "id": id, "flag": "archived" }));
    let summer = w.one::<String>(
        "SELECT c.id FROM grouping c JOIN entity e ON e.id = c.id WHERE c.kind = 'album' AND e.title = 'Summer'",
        &[],
    );
    w.ok(
        "edge.remove",
        json!({ "from": summer, "rel": "contains", "to": id }),
    );
    let best = id_of(&w.ok(
        "container.create",
        json!({ "kind": "album", "title": "Best" }),
    ));
    w.ok(
        "edge.add",
        json!({ "from": best, "rel": "contains", "to": id }),
    );

    let diffs = w.vault().read(|c| differences(c, &id)).expect("diffs");
    assert!(diffs.iter().any(|d| d.field == "starred"));
    assert!(diffs.iter().any(|d| d.field == "hidden"));
    let albums_diff = diffs
        .iter()
        .find(|d| d.field == "albums")
        .expect("albums diff");
    assert!(albums_diff.items.iter().any(|i| i.key == "summer"));
    assert!(albums_diff.items.iter().any(|i| i.key == "best"));

    // Next pass flips flags and drops Trips while adding Family; member's edits stand, Family is added.
    roll(
        &w,
        None,
        false,
        vec![shot(
            "P1",
            "photo-children",
            json!({
                "starred": false,
                "hidden": false,
                "albums": ["Summer", "Family"]
            }),
        )],
    );
    assert_eq!(
        w.one::<Option<String>>("SELECT starred_at FROM entity WHERE id = ?1", &[&id]),
        None
    );
    assert_eq!(
        w.one::<Option<String>>("SELECT archived_at FROM entity WHERE id = ?1", &[&id]),
        None
    );
    assert_eq!(
        w.strings(
            "SELECT e.title FROM edge x JOIN grouping c ON c.id = x.from_id JOIN entity e ON e.id = c.id
              WHERE x.rel = 'contains' AND x.to_id = ?1 AND c.kind = 'album' AND e.deleted_at IS NULL
              ORDER BY e.title",
            &[&id]
        ),
        vec!["Best", "Family"]
    );

    // take_stated per item ("summer") and whole ("albums").
    w.ok(
        "follow.take_stated",
        json!({ "entity": id, "field": "albums", "item_key": "summer" }),
    );
    assert_eq!(
        w.strings(
            "SELECT e.title FROM edge x JOIN grouping c ON c.id = x.from_id JOIN entity e ON e.id = c.id
              WHERE x.rel = 'contains' AND x.to_id = ?1 AND c.kind = 'album' AND e.deleted_at IS NULL
              ORDER BY e.title",
            &[&id]
        ),
        vec!["Best", "Family", "Summer"]
    );
    w.ok(
        "follow.take_stated",
        json!({ "entity": id, "field": "albums" }),
    );
    assert_eq!(
        w.strings(
            "SELECT e.title FROM edge x JOIN grouping c ON c.id = x.from_id JOIN entity e ON e.id = c.id
              WHERE x.rel = 'contains' AND x.to_id = ?1 AND c.kind = 'album' AND e.deleted_at IS NULL
              ORDER BY e.title",
            &[&id]
        ),
        vec!["Family", "Summer"]
    );
}

#[test]
fn follow_files_syncs_file_created_at_folder_path_and_tags() {
    let w = world("dpf_files_tier2");
    let root = folder(&w, "Drive");
    let store = w.vault().blobs().expect("store");
    let raw = b"tax-pdf-bytes";
    let blob = store.put(raw).expect("put");

    let first = w.ok(
        "follow.files",
        json!({
            "origin": { "ref": "/Drive", "label": "Drive", "fills": root, "device_id": "phone-a" },
            "records": [{
                "external_id": "/Drive/2025/Q1/w2.pdf",
                "device_id": "phone-a",
                "size": raw.len(),
                "fields": {
                    "title": "w2.pdf",
                    "blob": blob,
                    "media_type": "application/pdf",
                    "file_created_at": "2024-01-15T12:00:00+02:00",
                    "folder_path": "/2025//Q1/",
                    "tags": ["Tax", "receipts"]
                }
            }],
            "complete": true
        }),
    );
    assert_eq!(first["added"], json!(1));
    let doc_id = entity_of(&w, "/Drive/2025/Q1/w2.pdf");
    assert_eq!(
        w.one::<Option<String>>(
            "SELECT file_created_at FROM document WHERE id = ?1",
            &[&doc_id]
        )
        .as_deref(),
        Some("2024-01-15T10:00:00.000Z")
    );
    let q1_id = w.one::<String>("SELECT parent_id FROM entity WHERE id = ?1", &[&doc_id]);
    assert_eq!(
        w.one::<String>("SELECT title FROM entity WHERE id = ?1", &[&q1_id]),
        "Q1"
    );
    let y2025_id = w.one::<String>("SELECT parent_id FROM entity WHERE id = ?1", &[&q1_id]);
    assert_eq!(
        w.one::<String>("SELECT title FROM entity WHERE id = ?1", &[&y2025_id]),
        "2025"
    );
    assert_eq!(
        w.one::<String>("SELECT parent_id FROM entity WHERE id = ?1", &[&y2025_id]),
        root
    );
    assert_eq!(
        w.strings(
            "SELECT e.title FROM edge x JOIN grouping c ON c.id = x.to_id JOIN entity e ON e.id = c.id
              WHERE x.from_id = ?1 AND x.rel = 'tagged' AND c.kind = 'tag' ORDER BY c.key",
            &[&doc_id]
        ),
        vec!["receipts", "Tax"]
    );
    assert!(
        w.vault()
            .read(|c| differences(c, &doc_id))
            .expect("diffs")
            .is_empty()
    );

    // Canonical separator / case rescan is unchanged and leaves no differences.
    let second = w.ok(
        "follow.files",
        json!({
            "origin": { "ref": "/Drive", "label": "Drive", "fills": root, "device_id": "phone-a" },
            "records": [{
                "external_id": "/Drive/2025/Q1/w2.pdf",
                "device_id": "phone-a",
                "size": raw.len(),
                "fields": {
                    "title": "w2.pdf",
                    "blob": blob,
                    "media_type": "application/pdf",
                    "file_created_at": "2024-01-15T10:00:00.000Z",
                    "folder_path": "2025/Q1",
                    "tags": ["tax", "Receipts"]
                }
            }],
            "complete": true
        }),
    );
    assert_eq!(second["unchanged"], json!(1));
    assert!(
        w.vault()
            .read(|c| differences(c, &doc_id))
            .expect("diffs")
            .is_empty()
    );

    // Member moves doc outside fills, untags Tax, and adds Urgent.
    w.ok("entity.move", json!({ "id": doc_id, "parent": null }));
    w.ok("tag.remove", json!({ "id": doc_id, "label": "Tax" }));
    w.ok("tag.add", json!({ "id": doc_id, "label": "Urgent" }));

    let diffs = w.vault().read(|c| differences(c, &doc_id)).expect("diffs");
    let fp_diff = diffs
        .iter()
        .find(|d| d.field == "folder_path")
        .expect("folder_path diff");
    assert_eq!(fp_diff.stated, json!("2025/Q1"));
    assert_eq!(fp_diff.held, json!(null));
    let tags_diff = diffs.iter().find(|d| d.field == "tags").expect("tags diff");
    assert!(tags_diff.items.iter().any(|i| i.key == "tax"));
    assert!(tags_diff.items.iter().any(|i| i.key == "urgent"));

    // Next pass updates folder_path -> 2025/Q2, adds Archived tag, updates file_created_at.
    w.ok(
        "follow.files",
        json!({
            "origin": { "ref": "/Drive", "label": "Drive", "fills": root, "device_id": "phone-a" },
            "records": [{
                "external_id": "/Drive/2025/Q1/w2.pdf",
                "device_id": "phone-a",
                "size": raw.len(),
                "fields": {
                    "title": "w2.pdf",
                    "blob": blob,
                    "media_type": "application/pdf",
                    "file_created_at": "2024-02-01T00:00:00Z",
                    "folder_path": "2025/Q2",
                    "tags": ["Tax", "receipts", "Archived"]
                }
            }],
            "complete": true
        }),
    );
    assert_eq!(
        w.one::<Option<String>>("SELECT parent_id FROM entity WHERE id = ?1", &[&doc_id]),
        None,
        "member move outside fills stands"
    );
    assert_eq!(
        w.one::<Option<String>>(
            "SELECT file_created_at FROM document WHERE id = ?1",
            &[&doc_id]
        )
        .as_deref(),
        Some("2024-02-01T00:00:00.000Z")
    );
    assert_eq!(
        w.strings(
            "SELECT e.title FROM edge x JOIN grouping c ON c.id = x.to_id JOIN entity e ON e.id = c.id
              WHERE x.from_id = ?1 AND x.rel = 'tagged' AND c.kind = 'tag' ORDER BY c.key",
            &[&doc_id]
        ),
        vec!["Archived", "receipts", "Urgent"]
    );

    // take_stated restores folder_path and tags.
    w.ok(
        "follow.take_stated",
        json!({ "entity": doc_id, "field": "folder_path" }),
    );
    let q2_id = w.one::<String>("SELECT parent_id FROM entity WHERE id = ?1", &[&doc_id]);
    assert_eq!(
        w.one::<String>("SELECT title FROM entity WHERE id = ?1", &[&q2_id]),
        "Q2"
    );
    assert_eq!(
        w.one::<String>("SELECT parent_id FROM entity WHERE id = ?1", &[&q2_id]),
        y2025_id,
        "reuses existing 2025 subfolder"
    );
    w.ok(
        "follow.take_stated",
        json!({ "entity": doc_id, "field": "tags" }),
    );
    assert_eq!(
        w.strings(
            "SELECT e.title FROM edge x JOIN grouping c ON c.id = x.to_id JOIN entity e ON e.id = c.id
              WHERE x.from_id = ?1 AND x.rel = 'tagged' AND c.kind = 'tag' ORDER BY c.key",
            &[&doc_id]
        ),
        vec!["Archived", "receipts", "Tax"]
    );
}
