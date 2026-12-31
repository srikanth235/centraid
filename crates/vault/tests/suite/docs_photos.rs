//! Docs, Photos and Places against the v0 tables (#1214): a document in a folder that is a place,
//! the bytes a replace keeps, a photograph over bytes that are not unique, where it was taken and
//! the map that reads it, places the member makes, albums, derivatives, and the two followed
//! stores (a picked folder of files, the camera roll). The trash, a star, a tag and a rename are
//! shared verbs proved in the shared tests; here they only arrange a state. The rules the database
//! holds for these tables are in `schema_rules.rs`; the archives are `document_portable.rs` and
//! `photo_portable.rs`.

use crate::common;

use centraid_vault::commands::{CommandCondition, CommandCtx, CommandDefinition, Idempotency};
use centraid_vault::index::viewport;
use common::world::World;
use serde_json::{Value, json};

fn world(seed: &str) -> World {
    let mut w = World {
        scratch: common::Scratch::founded_with_blobs(seed).expect("a vault"),
        registry: centraid_vault::commands::Registry::with_system_commands().expect("a registry"),
    };
    // One probe: replace a document's bytes and collect in the SAME commit (B3).
    w.registry
        .register(CommandDefinition::plain(
            "probe.replace_and_collect",
            "probe",
            r#"{"type":"object","additionalProperties":true}"#,
            Idempotency::Idempotent,
            &[] as &[CommandCondition],
            replace_and_collect,
        ))
        .expect("a probe");
    w
}

fn replace_and_collect(ctx: &CommandCtx<'_, '_>) -> centraid_vault::Result<Value> {
    ctx.connection().execute(
        "UPDATE document SET blob = ?2 WHERE id = ?1",
        [
            common::bind_param(ctx.required_str("id")?),
            common::bind_param(ctx.required_str("blob")?),
        ],
    )?;
    let released = centraid_vault::blob::collect(ctx.connection())?;
    Ok(json!({ "released": released }))
}

fn id_of(value: &Value) -> String {
    value["id"].as_str().expect("an id").to_owned()
}

/// Bytes the stage door would have claimed: persist the fixture in the attached store, then stage
/// its hash and size just as the upload path does.
fn bytes(w: &World, seed: &str) -> String {
    let hash = w
        .vault()
        .blobs()
        .expect("a store")
        .put(seed.as_bytes())
        .expect("stored");
    w.ok("blob.stage", json!({ "hash": hash, "size": seed.len() }));
    hash
}

#[test]
fn document_add_accepts_exactly_one_source_and_keeps_files_out_of_chat() {
    use centraid_vault::{Command, CommandStatus, Principal};
    let w = world("document-variants");
    let hash = bytes(&w, "local");
    let file = json!({"title":"File","media_type":"text/plain","blob":hash});
    let new_id = w.vault().ids().next();
    let source = json!([{"id":new_id,"expected_rev":0}]);
    let pdf = json!({"title":"Copy","id":new_id,"sources":source});
    for mixed in [
        json!({"title":"Text","media_type":"application/pdf"}),
        json!({"title":"Text","extracted_text":"scan"}),
        json!({"title":"Text","media_type":"text/plain","body_text":"words","blob":hash}),
        json!({"title":"Text","media_type":"text/plain","mentions":[],"blob":hash}),
        json!({"title":"Missing type","blob":hash}),
        json!({"title":"Missing id","sources":source}),
        json!({"title":"Copy","id":new_id,"sources":[]}),
        json!({"title":"Copy","id":new_id,"sources":source,"body_text":"words"}),
        json!({"title":"Copy","id":new_id,"sources":source,"media_type":"text/plain","blob":hash}),
    ] {
        let refusal = w.run("document.add", mixed);
        assert_eq!(refusal.predicate.as_deref(), Some("schema"));
        assert!(refusal.tables.is_empty());
    }
    let by_chat = |input| {
        w.vault()
            .execute(
                &w.registry,
                &Principal::owner("phone"),
                &Command::new("document.add", input).by("assist"),
            )
            .unwrap()
    };
    for input in [file.clone(), pdf] {
        let refusal = by_chat(input);
        assert_eq!(refusal.status, CommandStatus::Failed);
        assert!(refusal.tables.is_empty());
    }
    assert_eq!(
        by_chat(json!({"title":"Text","body_text":"words"})).status,
        CommandStatus::Executed
    );
    w.ok("document.add", file);
}

fn document(w: &World, title: &str, seed: &str, folder: Option<&str>) -> String {
    id_of(&w.ok(
        "document.add",
        json!({ "title": title, "blob": bytes(w, seed), "media_type": "application/pdf",
                 "parent_id": folder }),
    ))
}

fn folder(w: &World, title: &str, parent: Option<&str>) -> String {
    id_of(&w.ok(
        "container.add",
        json!({ "kind": "folder", "title": title, "parent_id": parent }),
    ))
}

fn photo(w: &World, seed: &str, extra: Value) -> Value {
    let mut input = json!({ "blob": bytes(w, seed), "media_type": "image/jpeg" });
    for (key, value) in extra.as_object().expect("an object") {
        input[key] = value.clone();
    }
    w.ok("photo.add", input)
}

fn place(w: &World, title: &str, extra: Value) -> String {
    let mut input = json!({ "title": title });
    for (key, value) in extra.as_object().expect("an object") {
        input[key] = value.clone();
    }
    id_of(&w.ok("place.add", input))
}

fn trashed(w: &World, id: &str) -> bool {
    w.one::<Option<String>>("SELECT deleted_at FROM entity WHERE id = ?1", &[id])
        .is_some()
}

fn home(w: &World, id: &str) -> Option<String> {
    w.one("SELECT parent_id FROM entity WHERE id = ?1", &[id])
}

fn hits(w: &World, term: &str, id: &str) -> i64 {
    w.one::<i64>("WITH hits AS (SELECT CASE WHEN s.rowid<0 THEN p.entity_n ELSE s.rowid END n FROM search s LEFT JOIN search_part p ON p.rowid=-s.rowid WHERE search MATCH ?1) SELECT count(DISTINCT e.id) FROM hits h JOIN search_entry s ON s.rowid=h.n JOIN entity e ON e.n=s.rowid OR EXISTS(SELECT 1 FROM edge l WHERE l.from_id=s.id AND l.to_id=e.id AND l.rel IN ('about','with')) WHERE e.id=?2", &[&format!("\"{term}\""), id])
}

fn plan(w: &World, sql: &str) -> String {
    w.vault()
        .read(|c| {
            let mut statement = c.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?;
            let rows = statement
                .query_map([], |row| row.get::<_, String>(3))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows.join(" | "))
        })
        .expect("a plan")
}

fn on_map(w: &World, id: &str) -> bool {
    w.vault()
        .read(|c| viewport(c, -180.0, 180.0, -90.0, 90.0, 1000))
        .expect("a viewport")
        .iter()
        .any(|point| point.id == id)
}

// ---------------------------------------------------------------------------------------------
// 1. Documents
// ---------------------------------------------------------------------------------------------

#[test]
fn identity_is_the_wrapper_two_documents_may_share_their_bytes() {
    let w = world("dp_identity");
    let a = document(&w, "Lease", "the same pages", None);
    let b = document(&w, "Lease copy", "the same pages", None);
    assert_ne!(a, b);
    assert_eq!(w.one::<i64>("SELECT COUNT(*) FROM blob", &[]), 1);
    assert_eq!(
        w.one::<i64>(
            "SELECT COUNT(DISTINCT blob) FROM document WHERE id IN (?1, ?2)",
            &[&a, &b]
        ),
        1
    );
}

#[test]
fn a_document_is_refused_with_a_sentence_and_an_upload_is_an_arrival() {
    let w = world("dp_refusals");
    let sentence = w.refused(
        "document.add",
        json!({ "title": "Ghost", "blob": "ab".repeat(32), "media_type": "text/plain" }),
    );
    assert!(
        sentence.contains("not in this device's content store"),
        "{sentence}"
    );
    let taxes = folder(&w, "Taxes", None);
    w.ok("entity.trash", json!({ "id": taxes }));
    let sentence = w.refused(
        "document.add",
        json!({ "title": "Late", "blob": bytes(&w, "x"), "media_type": "text/plain",
                 "parent_id": taxes }),
    );
    assert!(
        sentence.contains("Restore “Taxes” from Trash first."),
        "{sentence}"
    );
    let sentence = w.refused(
        "document.add",
        json!({ "title": " ", "blob": bytes(&w, "x"), "media_type": "text/plain" }),
    );
    assert!(
        sentence.contains("Enter a name for the document."),
        "{sentence}"
    );
    let list = w.container("list", "A list");
    let sentence = w.refused(
        "document.add",
        json!({ "title": "Wrong", "blob": bytes(&w, "x"), "media_type": "text/plain",
                 "parent_id": list }),
    );
    assert!(
        sentence.contains("That document can’t go inside"),
        "{sentence}"
    );
    // An upload says where it came from, in both columns or neither, and makes no origin.
    let id = id_of(&w.ok(
        "document.add",
        json!({ "title": "Scan", "blob": bytes(&w, "scan"), "media_type": "application/pdf",
                 "arrived_via": "upload", "arrived_label": "/Downloads/scan.pdf" }),
    ));
    assert_eq!(
        w.one::<String>(
            "SELECT arrived_via || ':' || arrived_label FROM entity WHERE id = ?1",
            &[&id]
        ),
        "upload:scan.pdf"
    );
    assert_eq!(w.one::<i64>("SELECT COUNT(*) FROM origin", &[]), 0);
    assert_eq!(w.one::<i64>("SELECT COUNT(*) FROM source", &[]), 0);
    // A way in that does not bring in a document is refused before anything is written.
    let wrong = w.vault().execute(
        &w.registry,
        &centraid_vault::Principal::owner("phone"),
        &centraid_vault::Command::new(
            "document.add",
            json!({ "title": "Odd", "blob": bytes(&w, "x"), "media_type": "text/plain",
                     "arrived_via": "picker", "arrived_label": "x" }),
        ),
    );
    assert!(
        wrong.is_err_and(|error| error.to_string().contains("does not bring in")),
        "a picker brings in photographs"
    );
}

#[test]
fn replacing_keeps_the_earlier_bytes_through_its_history_slot_and_a_restore_brings_them_back() {
    let w = world("dp_replace");
    let id = document(&w, "Scan", "first scan", None);
    let first = w.one::<String>("SELECT blob FROM document WHERE id = ?1", &[&id]);
    let second = bytes(&w, "second scan");
    w.ok("document.replace", json!({ "id": id, "blob": second }));
    assert_eq!(
        w.one::<String>("SELECT blob FROM document WHERE id = ?1", &[&id]),
        second
    );
    // The first bytes are the version's, named by a `revision_blob` row in the `blob` slot.
    assert_eq!(
        w.one::<String>(
            "SELECT rb.slot FROM revision r JOIN revision_blob rb
               ON rb.entity_id = r.entity_id AND rb.seq = r.seq
              WHERE r.entity_id = ?1 AND rb.blob = ?2",
            &[&id, &first]
        ),
        "blob"
    );
    // A collection finds nothing to release: the version names the old bytes.
    assert_eq!(w.ok("blob.collect", json!({}))["released"], json!([]));
    // The same bytes again revise nothing.
    let versions =
        |w: &World| w.one::<i64>("SELECT COUNT(*) FROM revision WHERE entity_id = ?1", &[&id]);
    let before = versions(&w);
    assert_eq!(
        w.ok("document.replace", json!({ "id": id, "blob": second }))["replaced"],
        json!(false)
    );
    assert_eq!(versions(&w), before);
    // Restoring the first version puts the first bytes back and keeps the second as a version.
    let seq = w.one::<i64>(
        "SELECT r.seq FROM revision r JOIN revision_blob rb
           ON rb.entity_id = r.entity_id AND rb.seq = r.seq
          WHERE r.entity_id = ?1 AND rb.blob = ?2",
        &[&id, &first],
    );
    w.ok("document.restore_version", json!({ "id": id, "seq": seq }));
    assert_eq!(
        w.one::<String>("SELECT blob FROM document WHERE id = ?1", &[&id]),
        first
    );
    assert_eq!(
        w.one::<i64>(
            "SELECT COUNT(*) FROM revision_blob WHERE entity_id = ?1 AND blob = ?2",
            &[&id, &second]
        ),
        1
    );
    // The title the version is shown with comes back with it.
    w.ok("entity.retitle", json!({ "id": id, "title": "Receipt" }));
    w.ok("document.restore_version", json!({ "id": id, "seq": seq }));
    assert_eq!(
        w.one::<String>("SELECT title FROM entity WHERE id = ?1", &[&id]),
        "Scan"
    );
    let sentence = w.refused("document.restore_version", json!({ "id": id, "seq": 99 }));
    assert!(
        sentence.contains("That version is no longer here."),
        "{sentence}"
    );
    // A trashed document is frozen, and its bytes survive a collection.
    w.ok("entity.trash", json!({ "id": id }));
    assert!(
        w.refused("document.replace", json!({ "id": id, "blob": second }))
            .contains("Restore “Scan” from Trash first.")
    );
    assert_eq!(w.ok("blob.collect", json!({}))["released"], json!([]));
}

#[test]
fn collecting_in_the_same_commit_as_a_replace_cannot_take_the_earlier_bytes() {
    let w = world("dp_same_commit");
    let id = document(&w, "Scan", "first", None);
    let first = w.one::<String>("SELECT blob FROM document WHERE id = ?1", &[&id]);
    let second = bytes(&w, "second");
    let out = w.ok(
        "probe.replace_and_collect",
        json!({ "id": id, "blob": second }),
    );
    assert_eq!(
        out["released"],
        json!([]),
        "the version about to be written names them"
    );
    assert_eq!(
        w.one::<i64>("SELECT COUNT(*) FROM blob WHERE hash = ?1", &[&first]),
        1
    );
    assert_eq!(
        w.one::<i64>(
            "SELECT COUNT(*) FROM revision_blob WHERE entity_id = ?1 AND blob = ?2",
            &[&id, &first]
        ),
        1
    );
}

#[test]
fn the_words_a_phone_read_out_of_a_file_are_what_it_is_found_by() {
    let w = world("dp_words");
    let id = id_of(&w.ok(
        "document.add",
        json!({ "title": "Scan 0041", "blob": bytes(&w, "scanned lease"),
                 "media_type": "application/pdf", "extracted_text": "monthly rent is due on the first" }),
    ));
    assert_eq!(hits(&w, "rent", &id), 1);
    w.ok(
        "document.replace",
        json!({ "id": id, "blob": bytes(&w, "rescanned lease"), "extracted_text": "deposit refunded" }),
    );
    assert_eq!(hits(&w, "rent", &id), 0);
    assert_eq!(hits(&w, "deposit", &id), 1);
    // The derivative is the blob's `text` variant, a text and no file.
    assert_eq!(
        w.one::<i64>(
            "SELECT COUNT(*) FROM derivative WHERE variant = 'text' AND out IS NULL",
            &[]
        ),
        2
    );
}

#[test]
fn a_new_text_import_is_searchable_through_the_last_word_and_keeps_explicit_extraction() {
    let w = world("dp_import_search");
    let store = w.vault().blobs().expect("store");
    let body = format!("Jasmine {} Nightfall", "a page of notes ".repeat(9_000));
    let add = |title: &str, bytes: &[u8], kind: &str, text: Option<&str>| {
        let hash = store.put(bytes).expect("stored");
        let mut input = json!({"title":title,"blob":hash,"size":bytes.len(),"media_type":kind});
        if let Some(text) = text {
            input["extracted_text"] = json!(text);
        }
        id_of(&w.ok("document.add", input))
    };
    let long = add("Itinerary", body.as_bytes(), "text/plain", None);
    for word in ["Jasmine", "Nightfall"] {
        assert_eq!(hits(&w, word, &long), 1);
    }
    let md = add(
        "Packing",
        "# 帆船\nMarigold".as_bytes(),
        "text/markdown",
        None,
    );
    assert_eq!(hits(&w, "Marigold", &md), 1);
    let raw = b"Seawater";
    let supplied = add("Report", raw, "text/plain", Some("Tidepool"));
    let duplicate = add("Copy", raw, "text/plain", None);
    for id in [supplied, duplicate] {
        assert_eq!(hits(&w, "Tidepool", &id), 1);
        assert_eq!(hits(&w, "Seawater", &id), 0);
    }
    let binary = add("Binary", b"Storm\0warning", "text/plain", None);
    assert_eq!(hits(&w, "Storm", &binary), 0);
    let invalid = add("Invalid", b"Harbour\xff", "text/plain", None);
    assert_eq!(hits(&w, "Harbour", &invalid), 0);
    let huge = format!("Solstice {}", "x".repeat(1024 * 1024));
    let large = add("Almanac", huge.as_bytes(), "text/plain", None);
    assert_eq!(hits(&w, "Solstice", &large), 0);
}

#[test]
fn text_is_written_through_the_blob_door_and_found_by_its_words() {
    let w = world("dp_text");
    let id = id_of(&w.ok(
        "document.add",
        json!({ "title": "Packing", "body_text": "passport and sunscreen" }),
    ));
    assert_eq!(hits(&w, "sunscreen", &id), 1);
    w.ok(
        "document.edit",
        json!({ "id": id, "body_text": "passport and umbrella" }),
    );
    assert_eq!(hits(&w, "sunscreen", &id), 0);
    assert_eq!(hits(&w, "umbrella", &id), 1);
    assert_eq!(
        w.one::<i64>("SELECT COUNT(*) FROM revision WHERE entity_id = ?1", &[&id]),
        1,
        "the words that were replaced are version one"
    );
    w.ok(
        "document.edit",
        json!({ "id": id, "title": "Packing list" }),
    );
    assert_eq!(
        w.one::<String>("SELECT title FROM entity WHERE id = ?1", &[&id]),
        "Packing list"
    );
    let pdf = document(&w, "Scan", "pages", None);
    assert!(
        w.refused("document.edit", json!({ "id": pdf, "body_text": "x" }))
            .contains("text")
    );
    let big = "x".repeat(64 * 1024 + 1);
    assert!(
        w.refused("document.edit", json!({ "id": id, "body_text": big }))
            .contains("That text is too long to write here. Add it as a file instead.")
    );
}

// ---------------------------------------------------------------------------------------------
// 2. Folders are places
// ---------------------------------------------------------------------------------------------

#[test]
fn a_document_sits_in_one_folder_and_moves_through_entity_move() {
    let w = world("dp_move");
    let (taxes, trips) = (folder(&w, "Taxes", None), folder(&w, "Trips", None));
    let id = document(&w, "Return", "return", Some(&taxes));
    assert_eq!(home(&w, &id).as_deref(), Some(taxes.as_str()));
    w.ok("entity.move", json!({ "id": id, "parent_id": trips }));
    assert_eq!(home(&w, &id).as_deref(), Some(trips.as_str()));
    w.ok("entity.move", json!({ "id": id, "parent_id": null }));
    assert_eq!(home(&w, &id), None);
    // The home is one column: there is no second place a document is in.
    assert_eq!(
        w.one::<i64>(
            "SELECT COUNT(*) FROM pragma_table_info('document') WHERE name LIKE '%folder%'",
            &[]
        ),
        0
    );
    // Two siblings may repeat a name; a folder sits in a folder, and never inside itself.
    let again = folder(&w, "Taxes", None);
    assert_ne!(again, taxes);
    let nested = folder(&w, "2025", Some(&taxes));
    let deeper = folder(&w, "Receipts", Some(&nested));
    let sentence = w.refused("entity.move", json!({ "id": taxes, "parent_id": deeper }));
    assert!(sentence.contains("inside"), "{sentence}");
    let sentence = w.refused("entity.move", json!({ "id": taxes, "parent_id": taxes }));
    assert!(sentence.contains("inside"), "{sentence}");
    // A document belongs in two places by a tag, not by a second home.
    w.ok("tag.add", json!({ "id": id, "label": "tax" }));
    assert_eq!(home(&w, &id), None);
}

#[test]
fn a_folder_takes_its_contents_to_the_trash_and_brings_back_exactly_those() {
    let w = world("dp_folder_trash");
    let taxes = folder(&w, "Taxes", None);
    let nested = folder(&w, "2025", Some(&taxes));
    let inner = document(&w, "W-2", "w2", Some(&nested));
    let direct = document(&w, "Return", "return", Some(&taxes));
    let earlier = document(&w, "Old", "old", Some(&taxes));
    // One document was trashed on its own before the folder was.
    w.ok("entity.trash", json!({ "id": earlier }));
    w.ok("entity.trash", json!({ "id": taxes }));
    for (gone, by) in [(&nested, &taxes), (&direct, &taxes), (&inner, &nested)] {
        assert!(trashed(&w, gone), "{gone} went with the folder");
        assert_eq!(
            w.one::<String>("SELECT trashed_by FROM entity WHERE id = ?1", &[gone]),
            *by,
            "named by the holder that took it"
        );
    }
    assert_eq!(
        w.one::<Option<String>>("SELECT trashed_by FROM entity WHERE id = ?1", &[&earlier]),
        None,
        "the one trashed on its own is not the folder's"
    );
    w.ok("entity.restore", json!({ "id": taxes }));
    for back in [&taxes, &nested, &inner, &direct] {
        assert!(!trashed(&w, back), "{back} came back with the folder");
    }
    assert!(
        trashed(&w, &earlier),
        "exactly what the folder took came back"
    );
    assert_eq!(home(&w, &inner).as_deref(), Some(nested.as_str()));
}

#[test]
fn one_file_restored_out_of_a_trashed_folder_lands_at_the_top() {
    let w = world("dp_restore_out");
    let taxes = folder(&w, "Taxes", None);
    let id = document(&w, "Return", "return", Some(&taxes));
    let other = document(&w, "Other", "other", Some(&taxes));
    w.ok("entity.trash", json!({ "id": taxes }));
    w.ok("entity.restore", json!({ "id": id }));
    assert!(!trashed(&w, &id));
    assert_eq!(home(&w, &id), None, "it left the trashed folder first");
    assert!(trashed(&w, &taxes) && trashed(&w, &other));
    // A purge of the folder takes what went with it and keeps the one restored on its own.
    w.ok("entity.purge", json!({ "id": taxes }));
    assert_eq!(
        w.one::<i64>(
            "SELECT COUNT(*) FROM entity WHERE id IN (?1, ?2)",
            &[&taxes, &other]
        ),
        0
    );
    assert!(!trashed(&w, &id));
}

#[test]
fn documents_in_a_folder_are_one_index_seek() {
    let w = world("dp_plan");
    let taxes = folder(&w, "Taxes", None);
    document(&w, "Return", "return", Some(&taxes));
    let in_folder = plan(
        &w,
        &format!(
            "SELECT id FROM entity WHERE parent_id = '{taxes}' AND kind = 'document'
               AND deleted_at IS NULL ORDER BY updated_at DESC"
        ),
    );
    assert!(in_folder.contains("entity_by_home"), "{in_folder}");
    assert!(!in_folder.contains("TEMP B-TREE"), "{in_folder}");
    assert!(!in_folder.contains("SCAN"), "{in_folder}");
    // At the top level: the kind's list by last edited, nothing sorted.
    let top = plan(
        &w,
        "SELECT id FROM entity WHERE kind = 'document' AND deleted_at IS NULL
           AND parent_id IS NULL ORDER BY updated_at DESC",
    );
    assert!(top.contains("entity_by_updated"), "{top}");
    assert!(!top.contains("TEMP B-TREE"), "{top}");
}

// ---------------------------------------------------------------------------------------------
// 3. Photographs: the same bytes commit once
// ---------------------------------------------------------------------------------------------

#[test]
fn the_same_bytes_offered_twice_commit_once_and_a_trashed_photograph_stays_trashed() {
    let w = world("dp_photo_once");
    let first = photo(&w, "sunset", json!({ "title": "Sunset" }));
    assert_eq!(first["deduped"], json!(false));
    let id = id_of(&first);
    let again = photo(&w, "sunset", json!({ "title": "Another" }));
    assert_eq!(
        (id_of(&again), again["deduped"].clone()),
        (id.clone(), json!(true))
    );
    assert_eq!(w.one::<i64>("SELECT COUNT(*) FROM photo", &[]), 1);
    // The member trashes it; offered again, it commits nothing and is not pulled out of the trash.
    w.ok("entity.trash", json!({ "id": id }));
    let stamp = w.stamp(&id);
    let again = photo(&w, "sunset", json!({ "burst": "b1" }));
    assert_eq!(id_of(&again), id);
    assert_eq!(again["trashed"], json!(true));
    assert!(trashed(&w, &id), "re-offering is not a restore");
    assert_eq!(
        w.stamp(&id),
        stamp,
        "a trashed photograph is left exactly as it was"
    );
    assert_eq!(w.one::<i64>("SELECT COUNT(*) FROM photo", &[]), 1);
    // A burst the bytes now name is filled on a live photograph that has none.
    let live = id_of(&photo(&w, "pier", json!({})));
    photo(&w, "pier", json!({ "burst": "b2" }));
    assert_eq!(
        w.one::<String>("SELECT burst FROM photo WHERE id = ?1", &[&live]),
        "b2"
    );
    // Once purged its bytes are gone with it, so the same bytes are a new photograph.
    w.ok("entity.purge", json!({ "id": id }));
    let fresh = photo(&w, "sunset", json!({}));
    assert_eq!(fresh["deduped"], json!(false));
    assert_ne!(id_of(&fresh), id);
}

#[test]
fn creation_location_belongs_only_to_fresh_captures_without_an_existing_place() {
    use centraid_vault::creation_place::CreationPlace;
    let w = world("creation-place");
    let point = Some(CreationPlace {
        lat_e2: 3800,
        lon_e2: -900,
    });
    for via in ["picker", "share"] {
        let id = id_of(&photo(
            &w,
            via,
            json!({ "arrived_via":via, "arrived_label":"picked.jpg" }),
        ));
        assert!(
            !w.vault().set_creation_place(&id, point).unwrap().value,
            "{via}"
        );
    }
    let raw = id_of(&photo(&w, "without-origin", json!({})));
    assert!(!w.vault().set_creation_place(&raw, point).unwrap().value);
    let existing = id_of(&photo(
        &w,
        "prior-coordinates",
        json!({"arrived_via":"camera","arrived_label":"shot.jpg","lat":48.8584,"lon":2.2945}),
    ));
    assert!(
        !w.vault()
            .set_creation_place(&existing, point)
            .unwrap()
            .value
    );
    assert_eq!(
        w.one::<f64>("SELECT lat FROM photo WHERE id = ?1", &[&existing]),
        48.8584
    );

    let capture = |seed| {
        id_of(&photo(
            &w,
            seed,
            json!({"arrived_via":"camera","arrived_label":"photo.jpg"}),
        ))
    };
    let shot = capture("fresh");
    let commit = w.vault().set_creation_place(&shot, point).unwrap();
    assert!(commit.value);
    assert!(commit.tables.iter().any(|table| table == "creation_place"));
    assert!(
        !w.vault()
            .set_creation_place(
                &shot,
                Some(CreationPlace {
                    lat_e2: 1000,
                    lon_e2: 2000
                })
            )
            .unwrap()
            .value
    );
    assert_eq!(
        w.one::<i64>(
            "SELECT lat_e2 FROM creation_place WHERE entity_id=?1",
            &[&shot]
        ),
        3800
    );
    assert!(
        w.one::<Option<f64>>("SELECT lat FROM photo WHERE id=?1", &[&shot])
            .is_none()
    );
    assert!(w.vault().set_creation_place(&shot, None).unwrap().value);
    assert_eq!(
        w.one::<i64>(
            "SELECT COUNT(*) FROM creation_place WHERE entity_id=?1",
            &[&shot]
        ),
        0
    );
    let trashed = capture("trashed");
    w.ok("entity.trash", json!({"ids":[trashed]}));
    assert!(!w.vault().set_creation_place(&trashed, point).unwrap().value);
    let stale = capture("stale");
    w.scratch.clock.advance_ms(60_001);
    assert!(!w.vault().set_creation_place(&stale, point).unwrap().value);
}

#[test]
fn a_picked_photograph_is_an_arrival_and_the_form_follows_the_bytes() {
    let w = world("dp_photo_arrival");
    let id = id_of(&photo(
        &w,
        "picked",
        json!({ "arrived_via": "picker", "arrived_label": "IMG_0001.jpg" }),
    ));
    assert_eq!(
        w.one::<String>("SELECT arrived_via FROM entity WHERE id = ?1", &[&id]),
        "picker"
    );
    assert_eq!(w.one::<i64>("SELECT COUNT(*) FROM origin", &[]), 0);
    assert_eq!(w.one::<i64>("SELECT COUNT(*) FROM source", &[]), 0);
    let film = id_of(&w.ok(
        "photo.add",
        json!({ "blob": bytes(&w, "film"), "media_type": "video/mp4", "duration_s": 3.5 }),
    ));
    let page = id_of(&w.ok(
        "photo.add",
        json!({ "blob": bytes(&w, "page"), "media_type": "application/pdf" }),
    ));
    let form = |id: &str| w.one::<String>("SELECT form FROM photo WHERE id = ?1", &[id]);
    assert_eq!(
        (
            form(&id).as_str(),
            form(&film).as_str(),
            form(&page).as_str()
        ),
        ("photo", "video", "scan")
    );
    let sentence = w.refused(
        "photo.add",
        json!({ "blob": bytes(&w, "song"), "media_type": "audio/mpeg" }),
    );
    assert!(sentence.contains("Docs"), "{sentence}");
    let sentence = w.refused(
        "photo.add",
        json!({ "blob": bytes(&w, "odd"), "media_type": "image/png", "form": "hologram" }),
    );
    assert!(sentence.contains("hologram"), "{sentence}");
    // The Videos and Scans shelves are one index walk by form.
    let shelf = plan(
        &w,
        "SELECT p.id FROM photo p JOIN entity e ON e.id = p.id
          WHERE p.form = 'video' AND e.deleted_at IS NULL ORDER BY p.effective_at DESC",
    );
    assert!(shelf.contains("photo_by_form"), "{shelf}");
    assert!(!shelf.contains("TEMP B-TREE"), "{shelf}");
    assert_eq!(
        w.strings("SELECT p.id FROM photo p WHERE p.form = 'video'", &[]),
        [film]
    );
}

#[test]
fn a_file_added_to_a_photo_or_a_document_stays_in_its_own_app_and_is_attached_there() {
    let w = world("dp_attach_to");
    let walk = id_of(&photo(&w, "walk", json!({})));
    let ticket = id_of(&w.ok(
        "document.add",
        json!({ "title": "Ticket", "blob": bytes(&w, "ticket"), "media_type": "application/pdf",
                 "attach_to": walk }),
    ));
    let attached = |from: &str| {
        w.strings(
            "SELECT to_id FROM edge WHERE from_id = ?1 AND rel = 'attached'",
            &[from],
        )
    };
    assert_eq!(attached(&walk), std::slice::from_ref(&ticket));
    assert_eq!(home(&w, &ticket), None);

    let again = photo(&w, "walk", json!({ "attach_to": ticket }));
    assert_eq!(id_of(&again), walk);
    assert_eq!(again["changed_ids"], json!([]));
    assert_eq!(attached(&ticket), std::slice::from_ref(&walk));

    w.ok("entity.trash", json!({ "ids": [walk] }));
    let other = document(&w, "Map", "map", None);
    let sentence = w.refused(
        "photo.add",
        json!({ "blob": bytes(&w, "walk"), "media_type": "image/jpeg", "attach_to": other }),
    );
    assert_eq!(
        sentence,
        "This photo is in the trash. Restore it, then add it here."
    );
    assert!(attached(&other).is_empty());
}

#[test]
fn an_edit_keeps_the_originals_date_place_coordinates_and_caption() {
    let w = world("dp_photo_edit");
    let cabin = place(&w, "The cabin", json!({ "lat": 61.0, "lon": 7.0 }));
    let original = id_of(&photo(
        &w,
        "original",
        json!({ "title": "Lake", "taken_at": "2025-07-01T10:00:00.000Z", "offset_min": 120,
                 "place_id": cabin, "lat": 61.001, "lon": 7.002 }),
    ));
    let edit = id_of(&w.ok(
        "photo.add",
        json!({ "blob": bytes(&w, "cropped"), "media_type": "image/jpeg", "edited_from": original }),
    ));
    let read = |col: &str, id: &str| {
        let plain = col.ends_with("_at") || col.ends_with("_id") || col == "edited_from";
        w.one::<Option<String>>(
            &if plain {
                format!("SELECT {col} FROM photo WHERE id = ?1")
            } else {
                format!("SELECT CAST({col} AS TEXT) FROM photo WHERE id = ?1")
            },
            &[id],
        )
    };
    assert_eq!(
        read("taken_at", &edit).as_deref(),
        Some("2025-07-01T10:00:00.000Z")
    );
    assert_eq!(read("place_id", &edit).as_deref(), Some(cabin.as_str()));
    assert_eq!(read("lat", &edit).as_deref(), Some("61.001"));
    assert_eq!(
        read("edited_from", &edit).as_deref(),
        Some(original.as_str())
    );
    assert_eq!(
        w.one::<String>("SELECT title FROM entity WHERE id = ?1", &[&edit]),
        "Lake"
    );
    // Said outright, the editor's own values win; lineage never loops.
    let own = id_of(&w.ok(
        "photo.add",
        json!({ "blob": bytes(&w, "filtered"), "media_type": "image/jpeg",
                 "edited_from": original, "title": "Lake, warm", "taken_at": "2025-07-02T00:00:00.000Z" }),
    ));
    assert_eq!(
        w.one::<String>("SELECT title FROM entity WHERE id = ?1", &[&own]),
        "Lake, warm"
    );
    let sentence = w.refused("photo.edit", json!({ "id": original, "edited_from": edit }));
    assert!(sentence.contains("its own edit"), "{sentence}");
    w.ok(
        "photo.edit",
        json!({ "id": edit, "taken_at": null, "offset_min": -60 }),
    );
    assert_eq!(read("taken_at", &edit), None);
    assert_eq!(read("offset_min", &edit).as_deref(), Some("-60"));
    // Edited-from has an index of its own: what was made from a photograph is a seek.
    let derived = plan(&w, "SELECT id FROM photo WHERE edited_from = 'x'");
    assert!(derived.contains("photo_by_edited_from"), "{derived}");
}

#[test]
fn an_edited_copy_shows_the_people_the_original_shows() {
    let w = world("dp_photo_edit_people");
    let (ada, gone, later) = (w.person("Ada"), w.person("Gone"), w.person("Later"));
    let original = id_of(&photo(&w, "original", json!({ "title": "Lake" })));
    for who in [&ada, &gone] {
        w.ok(
            "edge.add",
            json!({ "from": original, "rel": "depicts", "to": who }),
        );
    }
    w.ok("entity.trash", json!({ "id": gone }));
    let edit = id_of(&w.ok(
        "photo.add",
        json!({ "blob": bytes(&w, "cropped"), "media_type": "image/jpeg", "edited_from": original }),
    ));
    w.ok(
        "edge.add",
        json!({ "from": edit, "rel": "depicts", "to": later }),
    );
    let shown = |id: &str| {
        w.one::<String>(
            "SELECT COALESCE(group_concat(title, ', '), '') FROM (
               SELECT e.title FROM edge x JOIN entity e ON e.id = x.to_id
                WHERE x.from_id = ?1 AND x.rel = 'depicts' ORDER BY e.n)",
            &[id],
        )
    };
    assert_eq!(shown(&edit), "Ada, Later");
    assert_eq!(shown(&original), "Ada, Gone", "the original is untouched");
}

#[test]
fn a_live_photograph_keeps_its_clip_and_a_burst_is_one_index_seek() {
    let w = world("dp_photo_motion");
    let clip = w
        .vault()
        .blobs()
        .expect("a store")
        .put(b"the clip")
        .expect("stored");
    w.ok("blob.stage", json!({ "hash": clip, "size": 8 }));
    let id = id_of(&photo(
        &w,
        "live",
        json!({ "motion_blob": clip, "motion_size": 8, "motion_duration_s": 1.5, "burst": "b9" }),
    ));
    assert_eq!(
        w.one::<String>("SELECT motion_blob FROM photo WHERE id = ?1", &[&id]),
        clip
    );
    assert_eq!(
        w.one::<f64>("SELECT motion_duration_s FROM photo WHERE id = ?1", &[&id]),
        1.5
    );
    assert_eq!(
        w.one::<i64>("SELECT size FROM blob WHERE hash = ?1", &[&clip]),
        8
    );
    let sentence = w.refused(
        "photo.add",
        json!({ "blob": bytes(&w, "x"), "media_type": "image/jpeg", "motion_duration_s": 2 }),
    );
    assert!(sentence.contains("needs the clip"), "{sentence}");
    let sentence = w.refused(
        "photo.add",
        json!({ "blob": bytes(&w, "y"), "media_type": "image/jpeg",
                 "motion_blob": "cd".repeat(32) }),
    );
    assert!(
        sentence.contains("not in this device's content store"),
        "{sentence}"
    );
    // The clip is the photograph's, held while it is and collected with it.
    let released = w.ok("blob.collect", json!({}))["released"].clone();
    assert!(
        !released
            .as_array()
            .expect("a list")
            .iter()
            .any(|h| h.as_str() == Some(&clip))
    );
    let burst = plan(&w, "SELECT id FROM photo WHERE burst = 'b9'");
    assert!(burst.contains("photo_by_burst"), "{burst}");
    w.ok("entity.trash", json!({ "id": id }));
    let purged = w.ok("entity.purge", json!({ "id": id }));
    assert!(
        purged["released"]
            .as_array()
            .expect("a list")
            .iter()
            .any(|h| h.as_str() == Some(&clip)),
        "{purged}"
    );
}

// ---------------------------------------------------------------------------------------------
// 4. Where it was taken, and places
// ---------------------------------------------------------------------------------------------

#[test]
fn where_a_photograph_was_taken_is_kept_and_never_makes_a_place() {
    let w = world("dp_geo");
    let id = id_of(&photo(
        &w,
        "paris",
        json!({ "lat": 48.8584, "lon": 2.2945 }),
    ));
    assert_eq!(
        w.one::<f64>("SELECT lat FROM photo WHERE id = ?1", &[&id]),
        48.8584
    );
    assert_eq!(
        w.one::<i64>("SELECT COUNT(*) FROM place", &[]),
        0,
        "no place from a coordinate"
    );
    assert_eq!(
        w.one::<Option<String>>("SELECT place_id FROM photo WHERE id = ?1", &[&id]),
        None
    );
    assert!(on_map(&w, &id), "the viewport read returns it");
    let around = w
        .vault()
        .read(|c| viewport(c, 2.0, 3.0, 48.0, 49.0, 10))
        .expect("a box");
    assert_eq!(around.len(), 1);
    assert_eq!(
        (around[0].id.as_str(), around[0].kind.as_str()),
        (id.as_str(), "photo")
    );
    let elsewhere = w
        .vault()
        .read(|c| viewport(c, 100.0, 101.0, 0.0, 1.0, 10))
        .expect("a box");
    assert!(elsewhere.is_empty());
    // Half a coordinate is no coordinate.
    let sentence = w.refused(
        "photo.add",
        json!({ "blob": bytes(&w, "half"), "media_type": "image/jpeg", "lat": 1.0 }),
    );
    assert!(sentence.contains("go together"), "{sentence}");
    // The member corrects where it was taken, then clears it; the map follows.
    w.ok("photo.edit", json!({ "id": id, "lat": 40.0, "lon": -3.0 }));
    assert!(
        w.vault()
            .read(|c| viewport(c, -4.0, -2.0, 39.0, 41.0, 10))
            .expect("a box")
            .iter()
            .any(|p| p.id == id)
    );
    w.ok("photo.edit", json!({ "id": id, "lat": null, "lon": null }));
    assert!(!on_map(&w, &id));
    // A trashed photograph is not on the map.
    w.ok("photo.edit", json!({ "id": id, "lat": 40.0, "lon": -3.0 }));
    assert!(on_map(&w, &id));
    w.ok("entity.trash", json!({ "id": id }));
    assert!(!on_map(&w, &id));
}

#[test]
fn a_named_place_attaches_by_the_members_choice_and_is_found_by_its_name() {
    let w = world("dp_named_place");
    let id = id_of(&photo(
        &w,
        "tower",
        json!({ "lat": 48.8584, "lon": 2.2945 }),
    ));
    let tower = place(&w, "Tour Eiffel", json!({ "lat": 48.8584, "lon": 2.2945 }));
    // Nothing attaches it by itself, however near.
    assert_eq!(
        w.one::<Option<String>>("SELECT place_id FROM photo WHERE id = ?1", &[&id]),
        None
    );
    w.ok("photo.edit", json!({ "id": id, "place_id": tower }));
    assert_eq!(hits(&w, "eiffel", &id), 1);
    w.ok("place.locate", json!({ "id": tower, "locality": "Paris" }));
    assert_eq!(hits(&w, "paris", &id), 1);
    w.ok("place.locate", json!({ "id": tower, "locality": null }));
    assert_eq!(hits(&w, "paris", &id), 0);
    // The place is on the map as its own point, and the photograph keeps its own.
    assert!(on_map(&w, &tower) && on_map(&w, &id));
    // Setting the place leaves where it was taken alone; clearing it clears only the name.
    w.ok("photo.edit", json!({ "id": id, "place_id": null }));
    assert_eq!(hits(&w, "eiffel", &id), 0);
    assert_eq!(
        w.one::<f64>("SELECT lat FROM photo WHERE id = ?1", &[&id]),
        48.8584
    );
    assert!(
        w.refused("photo.edit", json!({ "id": id, "place_id": id }))
            .contains("not a place")
    );
    // A photograph taken at a place the member names at add time is attached; a trashed one is not.
    let at = photo(&w, "inside", json!({ "place_id": tower }));
    assert_eq!(
        w.one::<String>("SELECT place_id FROM photo WHERE id = ?1", &[&id_of(&at)]),
        tower
    );
    w.ok("entity.trash", json!({ "id": tower }));
    assert!(!on_map(&w, &tower));
    assert!(
        w.refused("photo.edit", json!({ "id": id, "place_id": tower }))
            .contains("Restore “Tour Eiffel” from Trash first.")
    );
}

#[test]
fn a_photo_edit_keeps_an_omitted_place_and_undo_restores_it_with_the_capture() {
    let w = world("photo_edit_place");
    let id = id_of(&photo(&w, "At home", json!({})));
    let home = place(&w, "Home", json!({}));
    let named = || w.one::<Option<String>>("SELECT place_id FROM photo WHERE id = ?1", &[&id]);
    let offset = || w.one::<Option<i64>>("SELECT offset_min FROM photo WHERE id = ?1", &[&id]);
    let mut input = json!({ "id":id, "place_id":id, "offset_min":180, "expected_rev":0 });
    assert!(
        w.refused("photo.edit", input.clone())
            .contains("not a place")
    );
    assert_eq!(offset(), None);
    input["place_id"] = json!(home);
    assert_eq!(w.ok("photo.edit", input.clone())["rev"], 1);
    input["expected_rev"] = json!(1);
    let same = w.ok("photo.edit", input);
    assert_eq!(same["changed"], false);
    assert_eq!(same["rev"], 1);

    let seq = w.one::<i64>("SELECT MAX(seq) FROM revision WHERE entity_id=?1", &[&id]);
    w.ok(
        "photo.edit",
        json!({"id":id, "offset_min":120, "expected_rev":1}),
    );
    assert_eq!(offset(), Some(120));
    assert_eq!(named().as_deref(), Some(home.as_str()));
    w.ok("history.restore_version", json!({"id":id, "seq":seq}));
    assert_eq!(offset(), None);
    assert_eq!(named(), None);
}

#[test]
fn photo_edit_revision_guard_refuses_a_stale_capture_form() {
    let w = world("photo_edit_revision_guard");
    let id = id_of(&photo(&w, "guarded-photo", json!({})));
    let first = w.ok(
        "photo.edit",
        json!({ "id": id, "lat": 40.0, "lon": -3.0, "expected_rev": 0 }),
    );
    assert!(first["rev"].as_i64().is_some());

    assert!(
        w.refused(
            "photo.edit",
            json!({ "id": id, "lat": 48.0, "lon": 2.0, "expected_rev": 0 })
        )
        .contains("changed")
    );
    assert_eq!(
        w.one::<f64>("SELECT lat FROM photo WHERE id = ?1", &[&id]),
        40.0
    );
    assert_eq!(
        w.one::<f64>("SELECT lon FROM photo WHERE id = ?1", &[&id]),
        -3.0
    );

    let destination = place(&w, "Guarded place", json!({}));
    let placed = w.ok(
        "photo.edit",
        json!({ "id": id, "place_id": destination, "expected_rev": 1 }),
    );
    assert!(placed["rev"].as_i64().is_some());
    assert!(
        w.refused(
            "photo.edit",
            json!({ "id": id, "place_id": null, "expected_rev": 1 })
        )
        .contains("changed")
    );
    assert_eq!(
        w.one::<String>("SELECT place_id FROM photo WHERE id = ?1", &[&id]),
        destination
    );
}

#[test]
fn a_place_is_made_edited_and_trashed_by_the_member_only() {
    let w = world("dp_places");
    let cabin = place(
        &w,
        "The cabin",
        json!({ "lat": 61.0, "lon": 7.0, "address": "Lake road 2" }),
    );
    assert!(on_map(&w, &cabin));
    assert!(
        w.refused("place.add", json!({ "title": " " }))
            .contains("Enter a name for the place.")
    );
    assert!(
        w.refused("place.add", json!({ "title": "Half", "lat": 1.0 }))
            .contains("together")
    );
    w.ok(
        "place.edit",
        json!({ "id": cabin, "title": "The lake house", "lat": 62.0, "lon": 8.0, "zone": "Europe/Oslo" }),
    );
    assert_eq!(
        w.one::<String>("SELECT title FROM entity WHERE id = ?1", &[&cabin]),
        "The lake house"
    );
    assert_eq!(
        w.one::<f64>("SELECT lon FROM place WHERE id = ?1", &[&cabin]),
        8.0
    );
    assert_eq!(
        w.one::<String>("SELECT address FROM place WHERE id = ?1", &[&cabin]),
        "Lake road 2",
        "what an edit did not name stays"
    );
    assert!(
        w.refused("place.edit", json!({ "id": cabin, "title": "  " }))
            .contains("Enter a name for the place.")
    );
    assert!(
        w.refused("place.edit", json!({ "id": cabin, "lat": 1.0 }))
            .contains("together")
    );
    w.ok(
        "place.edit",
        json!({ "id": cabin, "lat": null, "lon": null, "address": null }),
    );
    assert!(!on_map(&w, &cabin));
    // Trashed, it is frozen; restored, it is back.
    w.ok("entity.trash", json!({ "id": cabin }));
    assert!(
        w.refused("place.edit", json!({ "id": cabin, "title": "x" }))
            .contains("Restore “The lake house” from Trash first.")
    );
    w.ok("entity.restore", json!({ "id": cabin }));
    w.ok("place.edit", json!({ "id": cabin, "title": "Back" }));
    // A purge lets a photograph go of the place and keeps the photograph and where it was taken.
    let id = id_of(&photo(
        &w,
        "p",
        json!({ "lat": 1.0, "lon": 2.0, "place_id": cabin }),
    ));
    w.ok("entity.trash", json!({ "id": cabin }));
    w.ok("entity.purge", json!({ "id": cabin }));
    assert_eq!(
        w.one::<Option<String>>("SELECT place_id FROM photo WHERE id = ?1", &[&id]),
        None
    );
    assert_eq!(
        w.one::<f64>("SELECT lat FROM photo WHERE id = ?1", &[&id]),
        1.0
    );
    // No place was made by anything else along the way.
    assert_eq!(w.one::<i64>("SELECT COUNT(*) FROM place", &[]), 0);
}

// ---------------------------------------------------------------------------------------------
// 5. Albums, covers, derivatives
// ---------------------------------------------------------------------------------------------

fn album_order(w: &World, album: &str) -> Vec<String> {
    w.strings(
        "SELECT to_id FROM edge WHERE from_id = ?1 AND rel = 'contains' ORDER BY position",
        &[album],
    )
}

#[test]
fn an_album_adds_reorders_and_removes_and_a_photograph_may_be_in_two() {
    let w = world("dp_albums");
    let (summer, best) = (w.container("album", "Summer"), w.container("album", "Best"));
    let a = id_of(&photo(&w, "a", json!({})));
    let b = id_of(&photo(&w, "b", json!({})));
    let c = id_of(&photo(&w, "c", json!({})));
    for p in [&a, &b, &c] {
        w.ok(
            "edge.add",
            json!({ "from": summer, "rel": "contains", "to": p }),
        );
    }
    w.ok(
        "edge.add",
        json!({ "from": best, "rel": "contains", "to": a }),
    );
    assert_eq!(album_order(&w, &summer), [a.clone(), b.clone(), c.clone()]);
    assert_eq!(
        album_order(&w, &best),
        std::slice::from_ref(&a),
        "one photograph, two albums"
    );
    // Reorder: put the last first.
    w.ok(
        "edge.move",
        json!({ "from": summer, "to": c, "position": 0.5 }),
    );
    assert_eq!(album_order(&w, &summer), [c.clone(), a.clone(), b.clone()]);
    w.ok(
        "edge.remove",
        json!({ "from": summer, "rel": "contains", "to": a }),
    );
    assert_eq!(album_order(&w, &summer), [c.clone(), b.clone()]);
    assert_eq!(
        album_order(&w, &best),
        std::slice::from_ref(&a),
        "the other album still has it"
    );
    // An album's photographs in order are one index walk, nothing sorted.
    let walk = plan(
        &w,
        &format!(
            "SELECT to_id FROM edge WHERE from_id = '{summer}' AND rel = 'contains' AND position IS NOT NULL ORDER BY position"
        ),
    );
    assert!(walk.contains("edge_order"), "{walk}");
    assert!(!walk.contains("TEMP B-TREE"), "{walk}");
    // An album is a holder of nothing: trashing a photograph leaves its place in the album.
    w.ok("entity.trash", json!({ "id": b }));
    assert_eq!(album_order(&w, &summer), [c, b]);
}

#[test]
fn an_album_keeps_its_cover_while_the_photograph_is_there() {
    let w = world("dp_cover");
    let id = id_of(&photo(&w, "beach", json!({})));
    let blob = w.one::<String>("SELECT blob FROM photo WHERE id = ?1", &[&id]);
    let album = w.container("album", "Summer");
    w.ok(
        "edge.add",
        json!({ "from": album, "rel": "contains", "to": id }),
    );
    w.ok("album.set_cover", json!({ "id": album, "photo_id": id }));
    assert_eq!(
        w.one::<String>(
            "SELECT cover_photo_id FROM grouping WHERE id = ?1",
            &[&album]
        ),
        id,
        "the cover is the photograph itself"
    );
    let outsider = id_of(&photo(&w, "city", json!({})));
    assert!(
        w.refused(
            "album.set_cover",
            json!({ "id": album, "photo_id": outsider })
        )
        .contains("That photo isn’t in “Summer”.")
    );
    w.ok("entity.trash", json!({ "id": id }));
    let purged = w.ok("entity.purge", json!({ "id": id }));
    assert_eq!(
        w.one::<Option<String>>(
            "SELECT cover_photo_id FROM grouping WHERE id = ?1",
            &[&album]
        ),
        None
    );
    // A cover is a view of the photograph's bytes, not the album's content: no version keeps it,
    // so the purge releases the bytes it named.
    assert!(
        purged["released"]
            .as_array()
            .expect("a list")
            .iter()
            .any(|h| h.as_str() == Some(&blob)),
        "{purged}"
    );
    assert_eq!(
        w.one::<i64>(
            "SELECT COUNT(*) FROM revision_blob WHERE blob = ?1",
            &[&blob]
        ),
        0
    );
    assert_eq!(
        w.one::<i64>("SELECT COUNT(*) FROM blob WHERE hash = ?1", &[&blob]),
        0
    );
}

#[test]
fn derivatives_are_files_or_text_as_the_lookup_says_and_the_words_are_searchable() {
    let w = world("dp_derivatives");
    let id = id_of(&photo(
        &w,
        "beach",
        json!({ "phash": "abc", "thumbhash": "def" }),
    ));
    let blob = w.one::<String>("SELECT blob FROM photo WHERE id = ?1", &[&id]);
    // The hashes ride with the photograph as text variants.
    assert_eq!(
        w.strings(
            "SELECT variant FROM derivative WHERE blob = ?1 AND out IS NULL ORDER BY variant",
            &[&blob]
        ),
        ["phash", "thumbhash"]
    );
    // A caption is text, and the photograph is found by it.
    w.ok(
        "derivative.write",
        json!({ "blob": blob, "variant": "caption", "text": "dog on a beach" }),
    );
    assert_eq!(hits(&w, "dog", &id), 1);
    // A poster is a file, a caption is not: the lookup's `has_out` says so, not this crate.
    let caption_file = bytes(&w, "caption cannot be a file");
    let sentence = w.refused(
        "derivative.write",
        json!({ "blob": blob, "variant": "caption", "out": caption_file, "out_size": 25,
                 "media_type": "image/jpeg" }),
    );
    assert_eq!(
        sentence,
        "a caption is a value stored with the row, not a file"
    );
    let poster = bytes(&w, "poster frame");
    w.ok(
        "derivative.write",
        json!({ "blob": blob, "variant": "poster", "out": poster, "out_size": 12,
                 "media_type": "image/jpeg" }),
    );
    assert_eq!(
        w.one::<i64>(
            "SELECT has_out FROM derivative WHERE blob = ?1 AND variant = 'poster'",
            &[&blob]
        ),
        1
    );
    // A document's extracted text is a derivative of its bytes, and a rename of nothing re-reads it.
    let doc = document(&w, "Scan", "scan", None);
    let dblob = w.one::<String>("SELECT blob FROM document WHERE id = ?1", &[&doc]);
    w.ok(
        "derivative.write",
        json!({ "blob": dblob, "variant": "text", "text": "invoice number nine" }),
    );
    assert_eq!(hits(&w, "invoice", &doc), 1);
}

#[test]
fn restoring_an_album_version_leaves_its_current_cover_as_it_is() {
    let w = world("dp_cover_restore");
    let (a, b) = (
        id_of(&photo(&w, "first", json!({}))),
        id_of(&photo(&w, "second", json!({}))),
    );
    let album = w.container("album", "Summer");
    for p in [&a, &b] {
        w.ok(
            "edge.add",
            json!({ "from": album, "rel": "contains", "to": p }),
        );
    }
    w.ok("album.set_cover", json!({ "id": album, "photo_id": a }));
    w.ok(
        "entity.retitle",
        json!({ "id": album, "title": "Summer 2025" }),
    );
    w.ok("album.set_cover", json!({ "id": album, "photo_id": b }));
    // An earlier version of the album held another title; no version holds a cover.
    assert_eq!(
        w.one::<i64>(
            "SELECT COUNT(*) FROM revision_blob WHERE entity_id = ?1",
            &[&album]
        ),
        0
    );
    let seq = w.one::<i64>(
        "SELECT MIN(seq) FROM revision WHERE entity_id = ?1",
        &[&album],
    );
    w.ok(
        "history.restore_version",
        json!({ "id": album, "seq": seq }),
    );
    assert_eq!(
        w.one::<String>("SELECT title FROM entity WHERE id = ?1", &[&album]),
        "Summer",
        "the version came back"
    );
    assert_eq!(
        w.one::<String>(
            "SELECT cover_photo_id FROM grouping WHERE id = ?1",
            &[&album]
        ),
        b,
        "the cover is the album's current one"
    );
}

#[test]
fn edge_commands_refresh_search_facets_context_and_relation_scope() {
    let w = world("search_edge_writes");
    let photo = id_of(&photo(&w, "snapshot", json!({})));
    let person = w.person("Zinnia");
    let note = w.note("Hawthorn");
    let relation = json!({"from":note, "rel":"about", "to":person});
    w.ok("edge.add", relation.clone());
    let has_scope = || {
        w.one::<i64>(
        "SELECT instr(' '||s.scope||' ', ' r_'||e.n||' ')>0 FROM search_entry s, entity e WHERE s.id=?1 AND e.id=?2",
        &[&note, &person],
    )
    };
    assert_eq!(has_scope(), 1);
    w.ok("edge.remove", relation);
    assert_eq!(has_scope(), 0);

    for (from, rel, to, word) in [
        (&photo, "depicts", &person, "zinnia"),
        (&note, "attached", &photo, "hawthorn"),
    ] {
        let edge = json!({"from":from, "rel":rel, "to":to});
        w.ok("edge.add", edge.clone());
        assert_eq!(hits(&w, word, &photo), 1, "{rel} added");
        w.ok("edge.remove", edge);
        assert_eq!(hits(&w, word, &photo), 0, "{rel} removed");
    }
}

#[test]
fn flag_commands_update_search_ranking_and_place_trash_retracts_related_facets() {
    let w = world("search_flags_place");
    let place = place(&w, "Lookout", json!({"address":"Juniper Road"}));
    w.ok("place.locate", json!({"id":place,"locality":"Willowdale"}));
    let image = id_of(&photo(&w, "view", json!({"place_id":place})));
    let starred = || w.one::<i64>("SELECT flags & 4 FROM search_entry WHERE id=?1", &[&image]);
    assert_eq!(starred(), 0);
    for (command, expected) in [("flag.set", 4), ("flag.clear", 0)] {
        w.ok(command, json!({"id":image,"flag":"starred"}));
        assert_eq!(starred(), expected);
    }
    for (command, expected) in [("entity.trash", 0), ("entity.restore", 1)] {
        w.ok(command, json!({"id":place}));
        for term in ["lookout", "juniper", "willowdale"] {
            assert_eq!(hits(&w, term, &image), expected, "{term} after {command}");
        }
    }
    common::index::assert_equals_a_rebuild(w.scratch.dir(), "flag and place projections");
}

#[test]
fn document_text_backfills_local_files_preserving_metadata_and_page_positions() {
    let w = world("document_text_existing");
    let original = document(&w, "Board papers", "%PDF-same", None);
    let copy = document(&w, "Second copy", "%PDF-same", None);
    let hash = w.one::<String>("SELECT blob FROM document WHERE id=?1", &[&original]);
    let version = || w.one::<i64>("SELECT edit_version FROM entity WHERE id=?1", &[&original]);
    let before = version();
    let page = w.vault().documents_without_text(0).unwrap();
    assert_eq!(page.files.len(), 1);
    assert!(page.files[0].pdf);
    assert_eq!(page.files[0].hash, hash);
    assert_eq!(std::fs::read(&page.files[0].path).unwrap(), b"%PDF-same");
    w.vault()
        .accept_document_text(&hash, "harbour\u{c}\u{c}seabird")
        .unwrap();
    w.vault().accept_document_text(&hash, "conflict").unwrap();
    assert_eq!(version(), before);
    assert!(
        w.vault()
            .documents_without_text(0)
            .unwrap()
            .files
            .is_empty()
    );
    for id in [original, copy] {
        assert_eq!(hits(&w, "harbour", &id), 1);
        assert_eq!(hits(&w, "seabird", &id), 1);
        assert_eq!(hits(&w, "conflict", &id), 0);
        assert_eq!(
            w.one::<i64>("SELECT MAX(p.page) FROM search_part p JOIN search_entry e ON e.rowid=p.entity_n WHERE e.id=?1",&[&id]),
            3
        );
    }
    common::index::assert_equals_a_rebuild(w.scratch.dir(), "indexed document text");
}

#[test]
fn document_text_skips_unrelated_and_stale_files_and_never_overwrites_supplied_words() {
    let w = world("document_text_guard");
    photo(&w, "not a document", json!({}));
    let clip = bytes(&w, "movie");
    w.ok(
        "document.add",
        json!({"title":"Clip","blob":clip,"media_type":"video/mp4"}),
    );
    let scan = bytes(&w, "receipt");
    let id = id_of(&w.ok(
        "document.add",
        json!({"title":"Receipt","blob":scan,"media_type":"image/jpeg"}),
    ));
    let page = w.vault().documents_without_text(0).unwrap();
    assert_eq!(page.files.len(), 1);
    assert!(!page.files[0].pdf);
    w.ok("entity.trash", json!({"id":id}));
    w.vault().accept_document_text(&scan, "trashed").unwrap();
    assert!(
        w.vault()
            .documents_without_text(0)
            .unwrap()
            .files
            .is_empty()
    );
    w.ok("entity.restore", json!({"id":id}));
    assert_eq!(w.vault().documents_without_text(0).unwrap().files.len(), 1);
    let replacement = bytes(&w, "%PDF-new");
    w.ok(
        "document.replace",
        json!({"id":id,"blob":replacement,"media_type":"application/pdf","extracted_text":"corrected"}),
    );
    for hash in [&scan, &replacement, &clip] {
        w.vault().accept_document_text(hash, "stale").unwrap();
    }
    assert_eq!(
        w.one::<i64>("SELECT COUNT(*) FROM derivative WHERE text='stale'", &[]),
        0
    );
    assert_eq!(hits(&w, "corrected", &id), 1);
    assert!(
        w.vault()
            .documents_without_text(0)
            .unwrap()
            .files
            .is_empty()
    );
}

#[test]
fn document_text_pass_ends_even_when_one_file_cannot_be_decoded() {
    let w = world("document_text_pages");
    for n in 0..12 {
        document(&w, "Sheet", &format!("pages-{n}"), None);
    }
    let first = w.vault().documents_without_text(0).unwrap();
    assert!(first.next_before_row > 0);
    let second = w
        .vault()
        .documents_without_text(first.next_before_row)
        .unwrap();
    assert_eq!(second.next_before_row, 0);
    let all: std::collections::HashSet<_> = first
        .files
        .into_iter()
        .chain(second.files)
        .map(|f| f.hash)
        .collect();
    assert_eq!(all.len(), 12);
    for hash in all.iter().skip(1) {
        w.vault().accept_document_text(hash, "").unwrap();
    }
    assert_eq!(w.vault().documents_without_text(0).unwrap().files.len(), 1);
}

#[test]
fn document_changes_preserve_untouched_ocr_parts_and_their_vocabulary() {
    let w = world("search_ocr_parts");
    let id = document(&w, "Travel", "journey", None);
    let hash = w.one::<String>("SELECT blob FROM document WHERE id=?1", &[&id]);
    let write = |text| {
        w.ok(
            "derivative.write",
            json!({"blob":hash,"variant":"text","text":text}),
        )
    };
    write("harbour shared\u{c}coast shared");
    let second = || {
        w.one::<i64>("SELECT p.rowid FROM search_part p JOIN search_entry e ON e.rowid=p.entity_n WHERE e.id=?1 AND p.ordinal=1",&[&id])
    };
    let second_row = second();
    w.ok("document.add",json!({"title":"Receipt","blob":bytes(&w,"another scan"),"media_type":"application/pdf","extracted_text":"total"}));
    w.ok("flag.set", json!({"id":id,"flag":"starred"}));
    assert_eq!(second(), second_row);
    write("forest shared\u{c}coast shared");
    assert_eq!(second(), second_row);
    assert_eq!(hits(&w, "harbour", &id), 0);
    assert_eq!(hits(&w, "forest", &id), 1);
    assert_eq!(hits(&w, "coast", &id), 1);
    write("forest shared");
    assert_eq!(hits(&w, "coast", &id), 0);
    assert_eq!(w.one::<i64>("SELECT sources FROM search_word WHERE entity_n=(SELECT n FROM entity WHERE id=?1) AND term='shared'",&[&id]),1);
    common::index::assert_equals_a_rebuild(w.scratch.dir(), "changed and truncated document");
}

#[test]
fn derive_image_tiers_respects_existing_blob_derivatives_without_re_deriving() {
    let w = world("dp_derive_skip");
    // Minimal valid 1x1 transparent PNG.
    let png: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F,
        0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00,
        0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49,
        0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];
    let store = w.vault().blobs().expect("a store");
    let blob = store.put(png).expect("stored");
    let custom_thumb = store.put(b"custom-thumb").expect("thumb");
    w.ok("blob.stage", json!({ "hash": blob, "size": png.len() }));
    w.ok(
        "blob.stage",
        json!({ "hash": custom_thumb, "size": b"custom-thumb".len() }),
    );
    w.ok(
        "derivative.write",
        json!({
            "blob": blob,
            "variant": "thumb",
            "out": custom_thumb,
            "out_size": b"custom-thumb".len(),
            "media_type": "image/jpeg"
        }),
    );
    w.ok(
        "photo.add",
        json!({ "blob": blob, "media_type": "image/png" }),
    );
    let blob_bytes = centraid_vault::blob::require_hash("blob", &blob).unwrap();
    let variants: Vec<(String, String)> = w
        .vault()
        .read(|c| {
            let mut stmt =
                c.prepare("SELECT variant, out FROM derivative WHERE blob = ?1 ORDER BY variant")?;
            Ok(stmt
                .query_map([blob_bytes.as_slice()], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        centraid_vault::blob::encode_hash(&row.get::<_, Vec<u8>>(1)?),
                    ))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?)
        })
        .expect("variants");
    assert_eq!(variants, vec![("thumb".to_owned(), custom_thumb)]);
}

#[test]
fn captures_use_one_home_and_preserve_provenance_when_filed_or_albumed() {
    let w = world("dp_unified_containment");
    let txn = w.bare(centraid_vault::model::Kind::Transaction, "Coffee", None);
    let docs_folder = folder(&w, "Receipts", None);
    let album = w.container("album", "Spending");

    let captured_doc = id_of(&w.ok(
        "document.add",
        json!({
            "title": "Coffee Invoice",
            "blob": bytes(&w, "invoice-pdf"),
            "media_type": "application/pdf",
            "parent_id": &txn,
        }),
    ));
    let captured_photo = id_of(&w.ok(
        "photo.add",
        json!({
            "blob": bytes(&w, "receipt-jpg"),
            "media_type": "image/jpeg",
            "parent_id": &txn,
        }),
    ));

    for id in [&captured_doc, &captured_photo] {
        assert_eq!(
            w.one::<String>("SELECT parent_id FROM entity WHERE id = ?1", &[id]),
            txn
        );
    }
    assert_eq!(
        w.one::<i64>(
            "SELECT COUNT(*) FROM entity WHERE id = ?1 AND (parent_id IS NULL OR parent_kind = 'folder')",
            &[&captured_doc],
        ),
        0,
        "hidden capture excluded from Docs library filter"
    );
    assert_eq!(
        w.one::<i64>(
            "SELECT COUNT(*) FROM entity WHERE id = ?1 AND parent_id IS NULL",
            &[&captured_photo],
        ),
        0,
        "hidden capture excluded from Photos library filter"
    );

    w.ok(
        "entity.move",
        json!({ "id": &captured_doc, "parent_id": &docs_folder }),
    );
    assert_eq!(
        w.one::<Option<String>>(
            "SELECT parent_id FROM entity WHERE id = ?1",
            &[&captured_doc]
        )
        .as_deref(),
        Some(docs_folder.as_str())
    );
    assert_eq!(
        w.one::<String>(
            "SELECT from_id FROM edge WHERE to_id = ?1 AND rel = 'attached'",
            &[&captured_doc],
        ),
        txn,
        "filing a captured document into a folder keeps a link to its original owner"
    );

    w.ok(
        "edge.add",
        json!({ "from": &album, "rel": "contains", "to": &captured_photo }),
    );
    assert_eq!(
        w.one::<String>(
            "SELECT to_id FROM edge WHERE from_id = ?1 AND rel = 'contains' AND to_id = ?2",
            &[&album, &captured_photo],
        ),
        captured_photo
    );
    assert_eq!(
        w.one::<String>(
            "SELECT parent_id FROM entity WHERE id = ?1",
            &[&captured_photo],
        ),
        txn,
        "adding a captured photo to an album keeps a link to its original owner"
    );
}

#[test]
fn photo_edit_params_round_trip_and_keep_version_history() {
    let w = world("dp_edit_params");
    let bytes = b"\x89PNG\r\n\x1a\nfake-png";
    let blob = w
        .vault()
        .blobs()
        .expect("store")
        .put(bytes)
        .expect("put png");
    let v0 = json!({ "crop": [0.1, 0.1, 0.8, 0.8], "exposure": 0.25 });
    let added = w.ok(
        "photo.add",
        json!({
            "blob": blob,
            "media_type": "image/png",
            "size": bytes.len(),
            "edit_params": v0
        }),
    );
    let id = added["id"].as_str().expect("id").to_owned();
    assert_eq!(
        w.one::<Option<String>>("SELECT edit_params FROM photo WHERE id = ?1", &[&id])
            .as_deref()
            .and_then(|s| serde_json::from_str::<Value>(s).ok()),
        Some(v0.clone())
    );

    let v1 = json!({ "crop": [0.0, 0.0, 1.0, 1.0], "contrast": 1.2 });
    let edited = w.ok(
        "photo.edit",
        json!({ "id": &id, "expected_rev": 0, "edit_params": v1 }),
    );
    assert_eq!(edited["rev"], json!(1));

    let cleared = w.ok(
        "photo.edit",
        json!({ "id": &id, "expected_rev": 1, "edit_params": Value::Null }),
    );
    assert_eq!(cleared["rev"], json!(2));
    assert_eq!(
        w.one::<Option<String>>("SELECT edit_params FROM photo WHERE id = ?1", &[&id]),
        None
    );

    w.ok("history.restore_version", json!({ "id": &id, "seq": 2 }));
    assert_eq!(
        w.one::<Option<String>>("SELECT edit_params FROM photo WHERE id = ?1", &[&id])
            .as_deref()
            .and_then(|s| serde_json::from_str::<Value>(s).ok()),
        Some(v1)
    );
    w.ok("history.restore_version", json!({ "id": &id, "seq": 1 }));
    assert_eq!(
        w.one::<Option<String>>("SELECT edit_params FROM photo WHERE id = ?1", &[&id])
            .as_deref()
            .and_then(|s| serde_json::from_str::<Value>(s).ok()),
        Some(v0)
    );
}

#[test]
fn document_sniffs_media_type_tracks_original_name_and_updates_v2_text() {
    let w = world("dp_doc_sniff_v2");
    let store = w.vault().blobs().expect("store");
    let pdf_bytes = b"%PDF-1.7\n1 0 obj\n<<>>\nendobj\n";
    let pdf_blob = store.put(pdf_bytes).expect("put pdf");
    let html_bytes = b"<!DOCTYPE html><html><script>alert(1)</script></html>";
    let html_blob = store.put(html_bytes).expect("put html");
    let svg_bytes = b"<svg xmlns='http://www.w3.org/2000/svg'><script/></svg>";
    let svg_blob = store.put(svg_bytes).expect("put svg");
    let txt_v2_bytes = b"Updated policy terms on annual renewal";
    let txt_v2_blob = store.put(txt_v2_bytes).expect("put txt");

    let doc_id = w.ok(
        "document.add",
        json!({
            "title": "Tax Return 2025",
            "original_name": "scan_0042.bin",
            "blob": pdf_blob,
            "media_type": "application/octet-stream",
            "size": pdf_bytes.len(),
            "extracted_text": "First version OCR words"
        }),
    )["id"]
        .as_str()
        .expect("doc id")
        .to_owned();
    assert_eq!(
        w.one::<String>("SELECT media_type FROM document WHERE id = ?1", &[&doc_id]),
        "application/pdf"
    );
    assert_eq!(
        w.one::<Option<String>>(
            "SELECT original_name FROM document WHERE id = ?1",
            &[&doc_id]
        )
        .as_deref(),
        Some("scan_0042.bin")
    );

    // Replace with UTF-8 text without explicit `text`: extracts v2 text directly instead of keeping v1 OCR.
    w.ok(
        "document.replace",
        json!({
            "id": &doc_id,
            "blob": txt_v2_blob,
            "media_type": "text/plain",
            "size": txt_v2_bytes.len()
        }),
    );
    assert_eq!(
        w.one::<Option<String>>(
            "SELECT d2.text FROM document d
             LEFT JOIN derivative d2 ON d2.blob = d.blob AND d2.variant = 'text'
             WHERE d.id = ?1",
            &[&doc_id],
        )
        .as_deref(),
        Some("Updated policy terms on annual renewal")
    );

    // Explicitly passing empty string clears the extracted derivative on the active blob.
    w.ok(
        "document.replace",
        json!({
            "id": &doc_id,
            "blob": txt_v2_blob,
            "media_type": "text/plain",
            "size": txt_v2_bytes.len(),
            "extracted_text": ""
        }),
    );
    assert_eq!(
        w.one::<Option<String>>(
            "SELECT d2.text FROM document d
             LEFT JOIN derivative d2 ON d2.blob = d.blob AND d2.variant = 'text'
             WHERE d.id = ?1",
            &[&doc_id],
        ),
        None
    );

    // Spoofed HTML/SVG payloads are never stored as image/png or application/pdf.
    let spoofed_html = w.ok(
        "document.add",
        json!({
            "title": "Fake PNG",
            "blob": html_blob,
            "media_type": "image/png",
            "size": html_bytes.len()
        }),
    )["id"]
        .as_str()
        .expect("html doc")
        .to_owned();
    assert_eq!(
        w.one::<String>(
            "SELECT media_type FROM document WHERE id = ?1",
            &[&spoofed_html]
        ),
        "text/html"
    );

    let spoofed_svg = w.ok(
        "document.add",
        json!({
            "title": "Fake PDF",
            "blob": svg_blob,
            "media_type": "application/pdf",
            "size": svg_bytes.len()
        }),
    )["id"]
        .as_str()
        .expect("svg doc")
        .to_owned();
    assert_eq!(
        w.one::<String>(
            "SELECT media_type FROM document WHERE id = ?1",
            &[&spoofed_svg]
        ),
        "image/svg+xml"
    );
}

#[test]
fn document_expiry_date_fires_reminder_and_clears_when_removed() {
    let w = world("dp_doc_expiry");
    let bytes = b"%PDF-1.4\npassport";
    let blob = w.vault().blobs().expect("store").put(bytes).expect("put");

    let doc_id = w.ok(
        "document.add",
        json!({
            "title": "Passport",
            "blob": blob,
            "media_type": "application/pdf",
            "size": bytes.len(),
            "expires_on": "2030-06-15"
        }),
    )["id"]
        .as_str()
        .expect("doc id")
        .to_owned();

    let added = w.ok(
        "reminder.add",
        json!({ "entity_id": &doc_id, "offset_min": 60 }),
    );
    let reminder_id = added["id"].as_str().expect("reminder id").to_owned();

    let fire_key: String = w
        .vault()
        .read(|conn| {
            Ok(conn.query_row(
                "SELECT fire_key FROM ix.alert WHERE reminder_id = ?1",
                [centraid_vault::id::parse_id_bytes(&reminder_id)?],
                |r| r.get(0),
            )?)
        })
        .expect("index read");
    assert_eq!(fire_key, "2030-06-15T08:00");

    w.ok(
        "document.edit",
        json!({ "id": &doc_id, "expected_rev": 1, "expires_on": Value::Null }),
    );
    assert_eq!(
        w.one::<i64>(
            "SELECT COUNT(*) FROM reminder WHERE entity_id = ?1",
            &[&doc_id]
        ),
        0,
        "clearing expires_on deletes document reminders via trigger"
    );
    let refused = w.run(
        "reminder.add",
        json!({ "entity_id": &doc_id, "offset_min": 0 }),
    );
    assert!(
        crate::common::said(&refused)
            .unwrap_or_default()
            .contains("expiry")
    );
}

#[test]
fn photo_add_supports_raw_jpeg_companion_blob_and_paired_validation() {
    let w = world("dp_companion_blob");
    let raw = bytes(&w, "raw-dng-bytes");
    let store = w.vault().blobs().expect("store");
    let companion = store
        .put(b"jpeg-companion-bytes")
        .expect("stored companion");

    let id = id_of(&w.ok(
        "photo.add",
        json!({
            "blob": raw,
            "media_type": "image/x-adobe-dng",
            "companion_blob": companion,
            "companion_size": b"jpeg-companion-bytes".len(),
            "companion_media_type": "image/jpeg"
        }),
    ));
    assert_eq!(
        w.one::<Option<String>>("SELECT companion_blob FROM photo WHERE id = ?1", &[&id])
            .as_deref(),
        Some(companion.as_str())
    );
    assert_eq!(
        w.one::<Option<String>>(
            "SELECT companion_media_type FROM photo WHERE id = ?1",
            &[&id]
        )
        .as_deref(),
        Some("image/jpeg")
    );
    assert_eq!(
        w.one::<i64>("SELECT size FROM blob WHERE hash = ?1", &[&companion]),
        i64::try_from(b"jpeg-companion-bytes".len()).expect("len")
    );

    let released = w.ok("blob.collect", json!({}))["released"].clone();
    assert!(
        !released
            .as_array()
            .expect("list")
            .iter()
            .any(|h| h.as_str() == Some(companion.as_str())),
        "live companion_blob must not be collected"
    );

    assert!(
        w.refused(
            "photo.add",
            json!({
                "blob": bytes(&w, "raw-only"),
                "media_type": "image/x-adobe-dng",
                "companion_blob": companion
            }),
        )
        .contains("go together")
    );
    assert!(
        w.refused(
            "photo.add",
            json!({
                "blob": bytes(&w, "mt-only"),
                "media_type": "image/x-adobe-dng",
                "companion_media_type": "image/jpeg"
            }),
        )
        .contains("go together")
    );
    assert!(
        w.refused(
            "photo.add",
            json!({
                "blob": bytes(&w, "missing-companion"),
                "media_type": "image/x-adobe-dng",
                "companion_blob": "ef".repeat(32),
                "companion_media_type": "image/jpeg"
            }),
        )
        .contains("not in this device's content store")
    );

    w.ok("entity.trash", json!({ "id": id }));
    let purged = w.ok("entity.purge", json!({ "id": id }));
    assert!(
        purged["released"]
            .as_array()
            .expect("list")
            .iter()
            .any(|h| h.as_str() == Some(companion.as_str())),
        "purging photo releases companion_blob: {purged}"
    );
}

#[test]
fn document_add_records_optional_file_created_at_and_validates_instant() {
    let w = world("dp_doc_file_created_at");
    let doc_id = id_of(&w.ok(
        "document.add",
        json!({
            "title": "Contract",
            "blob": bytes(&w, "contract-pdf"),
            "media_type": "application/pdf",
            "file_created_at": "2024-05-01T08:30:00Z"
        }),
    ));
    assert_eq!(
        w.one::<Option<String>>(
            "SELECT file_created_at FROM document WHERE id = ?1",
            &[&doc_id]
        )
        .as_deref(),
        Some("2024-05-01T08:30:00.000Z")
    );

    let without_id = id_of(&w.ok(
        "document.add",
        json!({
            "title": "Plain",
            "blob": bytes(&w, "plain-pdf"),
            "media_type": "application/pdf"
        }),
    ));
    assert_eq!(
        w.one::<Option<String>>(
            "SELECT file_created_at FROM document WHERE id = ?1",
            &[&without_id]
        ),
        None
    );

    assert!(
        w.refused(
            "document.add",
            json!({
                "title": "Bad Date",
                "blob": bytes(&w, "bad-date"),
                "media_type": "application/pdf",
                "file_created_at": "not-an-instant"
            }),
        )
        .contains("ISO-8601")
    );
    assert!(
        w.refused(
            "document.add",
            json!({
                "title": "Pre-epoch",
                "blob": bytes(&w, "pre-epoch"),
                "media_type": "application/pdf",
                "file_created_at": "1969-12-31T23:59:59.000Z"
            }),
        )
        .contains("non-negative")
    );
}

fn parents(w: &World, ids: &[String]) -> Vec<Option<String>> {
    ids.iter().map(|id| home(w, id)).collect()
}

fn trash_then_undo_backwards(w: &World, holder: &str, held: &[String]) {
    let mut all = vec![holder.to_owned()];
    all.extend_from_slice(held);
    let before = parents(w, &all);
    let mut ids: Vec<Value> = w.ok("entity.trash", json!({ "id": holder }))["trashed"]
        .as_array()
        .expect("the trashed")
        .clone();
    assert_eq!(ids.len(), all.len());
    ids.reverse();
    w.ok("entity.restore", json!({ "ids": ids }));
    assert!(all.iter().all(|id| !trashed(w, id)));
    assert_eq!(parents(w, &all), before);
}

#[test]
fn an_undo_brings_a_holder_and_what_it_held_back_in_any_order() {
    let w = world("dp_undo_any_order");
    let calendar = w.container("calendar", "Family");
    let event = id_of(&w.ok(
        "event.add",
        json!({ "title": "Birthday", "starts": "2026-03-05", "parent_id": calendar }),
    ));
    trash_then_undo_backwards(&w, &calendar, &[event]);

    let list = w.container("task_list", "Errands");
    let task = id_of(&w.ok("task.add", json!({ "title": "Pack", "parent_id": list })));
    let subtask = id_of(&w.ok("task.add", json!({ "title": "Tape", "parent_id": task })));
    trash_then_undo_backwards(&w, &list, &[task, subtask]);

    let notebook = w.container("notebook", "Ideas");
    let note = id_of(&w.ok(
        "note.add",
        json!({ "title": "One", "body": "text", "parent_id": notebook }),
    ));
    trash_then_undo_backwards(&w, &notebook, &[note]);

    let taxes = folder(&w, "Taxes", None);
    let nested = folder(&w, "2025", Some(&taxes));
    let inner = document(&w, "W-2", "w2", Some(&nested));
    trash_then_undo_backwards(&w, &taxes, &[nested.clone(), inner.clone()]);

    let album = w.container("album", "Summer");
    let picture = id_of(&photo(&w, "beach", json!({})));
    w.ok(
        "edge.add",
        json!({ "from": album, "rel": "contains", "to": picture }),
    );
    trash_then_undo_backwards(&w, &album, &[]);
    assert!(!trashed(&w, &picture));
    assert_eq!(
        w.one::<i64>("SELECT COUNT(*) FROM edge WHERE from_id = ?1", &[&album]),
        1
    );

    w.ok("entity.trash", json!({ "id": inner }));
    w.ok("entity.trash", json!({ "id": nested }));
    w.ok("entity.trash", json!({ "id": taxes }));
    w.ok("entity.restore", json!({ "ids": [inner, nested, taxes] }));
    assert_eq!(home(&w, &inner), Some(nested.clone()));
    assert_eq!(home(&w, &nested), Some(taxes));
}

#[test]
fn what_is_held_by_a_trashed_holder_is_still_not_restored_without_it() {
    let w = world("dp_undo_child_only");
    let calendar = w.container("calendar", "Family");
    let event = id_of(&w.ok(
        "event.add",
        json!({ "title": "Birthday", "starts": "2026-03-05", "parent_id": calendar }),
    ));
    w.ok("entity.trash", json!({ "id": calendar }));
    for input in [json!({ "id": event }), json!({ "ids": [event] })] {
        assert!(
            w.refused("entity.restore", input)
                .contains("Restore “Family” from Trash first.")
        );
        assert!(trashed(&w, &event));
    }
}
