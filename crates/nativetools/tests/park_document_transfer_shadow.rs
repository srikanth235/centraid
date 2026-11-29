use centraid_assist::native::{Flags, park::Writes};
use centraid_domain::read::{Args, Reader};
use centraid_nativetools::vaultio::{Handle, SetClock, open_session};
use serde_json::json;

const NOW: &str = "2026-11-28T10:30:02";

fn shadow(path: &std::path::Path) -> centraid_assist::native::Session {
    open_session(
        path,
        NOW.parse().expect("clock parses"),
        "Sam Park",
        Flags {
            writes: Writes::Shadow,
            ..Flags::default()
        },
    )
    .expect("shadow session opens")
}

fn park(path: &std::path::Path) -> centraid_assist::native::Session {
    open_session(
        path,
        NOW.parse().expect("clock parses"),
        "Sam Park",
        Flags {
            compose: false,
            writes: Writes::Park,
            ..Flags::default()
        },
    )
    .expect("park session opens")
}

#[test]
fn document_create_text_matches_world_and_one_undo_removes_it() {
    let dir = tempfile::tempdir().expect("temporary vault directory");
    let path = dir.path().join("vault.db");
    let setup = Handle::create(
        &path,
        SetClock::at(1_795_687_200_000),
        "park-document-create",
        "Sam Park",
    )
    .expect("scratch vault founds");
    let folder_id = "019a1111-1111-7111-8111-aaaaaaaaaaaa";
    let folder = setup
        .run(
            "container.create",
            json!({"id":folder_id,"kind":"folder","title":"Shared files"}),
        )
        .expect("folder creation executes");
    assert!(folder.ok, "{folder:?}");
    drop(setup);

    let mut session = shadow(&path);
    let folders = session.call("find", &json!({"kind":"folder","text":"Shared files"}));
    let folder_ref = folders["effect"]["rows"]
        .as_array()
        .and_then(|rows| rows.first())
        .and_then(|row| row["n"].as_u64())
        .map(|n| format!("#{n}"))
        .expect("find supplies the folder's selectable reference");
    let created = session.call(
        "create",
        &json!({"kind":"document","args":{"name":"Meeting notes","text":"Decisions from today","folder":folder_ref}}),
    );
    assert!(
        created["text"]
            .as_str()
            .is_some_and(|text| text.starts_with("created:")),
        "{created}"
    );
    assert!(session.take_drift().is_empty(), "create drift");
    let id = created["effect"]["diff"]["rows"]
        .as_array()
        .and_then(|rows| {
            rows.iter().find_map(|row| {
                (row["kind"] == "document" && row["change"] == "created")
                    .then(|| row["id"].as_str())
                    .flatten()
            })
        })
        .expect("created document id appears in the real diff");
    let detail = Reader::open(&path)
        .expect("reader opens")
        .run(
            &centraid_domain::apps::docs::BY_ID,
            &Args::new().text("id", id),
        )
        .expect("typed document detail read succeeds")
        .rows
        .into_iter()
        .next()
        .expect("document is present");
    assert_eq!(detail.title, "Meeting notes");
    assert_eq!(detail.parent_id.as_deref(), Some(folder_id));
    assert_eq!(detail.body_text.as_deref(), Some("Decisions from today"));

    let next = session.user("Undo that document creation.");
    assert!(!next["ends_turn"].as_bool().unwrap_or(false), "{next}");
    let undone = session.call("do", &json!({"verb":"undo"}));
    assert!(
        undone["text"]
            .as_str()
            .is_some_and(|text| text.contains("undone")),
        "{undone}"
    );
    assert!(
        session.take_drift().is_empty(),
        "document create Undo drift"
    );
    let docs = Reader::open(&path)
        .expect("reader opens")
        .run(
            &centraid_domain::apps::docs::BY_ID,
            &Args::new().text("id", id),
        )
        .expect("typed document detail after Undo succeeds")
        .rows;
    assert!(
        docs.is_empty(),
        "Undo trashes the created document: {docs:?}"
    );
}

#[test]
fn document_title_edit_matches_world_and_one_undo_restores_it() {
    let dir = tempfile::tempdir().expect("temporary vault directory");
    let path = dir.path().join("vault.db");
    let setup = Handle::create(
        &path,
        SetClock::at(1_795_687_200_000),
        "park-document-edit",
        "Sam Park",
    )
    .expect("scratch vault founds");
    let doc_id = "019a1111-1111-7111-8111-bbbbbbbbbbbb";
    let created = setup
        .run(
            "document.create_text",
            json!({"id":doc_id,"title":"Old title","body_text":"Original body"}),
        )
        .expect("document creation executes");
    assert!(created.ok, "{created:?}");
    drop(setup);

    let mut session = shadow(&path);
    let found = session.call("find", &json!({"kind":"document","text":"Old title"}));
    assert!(
        found["text"]
            .as_str()
            .is_some_and(|text| text.contains("Old title")),
        "{found}"
    );
    let edited = session.call("edit", &json!({"rows":"@1","args":{"name":"New title"}}));
    assert!(edited["effect"].get("error").is_none(), "{edited}");
    assert!(session.take_drift().is_empty(), "document title edit drift");
    let detail = Reader::open(&path)
        .expect("reader opens")
        .run(
            &centraid_domain::apps::docs::BY_ID,
            &Args::new().text("id", doc_id),
        )
        .expect("typed document detail read succeeds")
        .rows
        .into_iter()
        .next()
        .expect("document remains present");
    assert_eq!(detail.title, "New title");
    assert_eq!(detail.body_text.as_deref(), Some("Original body"));

    let next = session.user("Undo that title edit.");
    assert!(!next["ends_turn"].as_bool().unwrap_or(false), "{next}");
    let undone = session.call("do", &json!({"verb":"undo"}));
    assert!(
        undone["text"]
            .as_str()
            .is_some_and(|text| text.contains("undone")),
        "{undone}"
    );
    assert!(session.take_drift().is_empty(), "document title Undo drift");
    let detail = Reader::open(&path)
        .expect("reader opens")
        .run(
            &centraid_domain::apps::docs::BY_ID,
            &Args::new().text("id", doc_id),
        )
        .expect("typed document detail after Undo succeeds")
        .rows
        .into_iter()
        .next()
        .expect("document remains present after Undo");
    assert_eq!(detail.title, "Old title");
    assert_eq!(detail.body_text.as_deref(), Some("Original body"));
}

#[test]
fn transfer_unlink_uses_typed_pair_and_one_undo_relinks_both_halves() {
    let dir = tempfile::tempdir().expect("temporary vault directory");
    let path = dir.path().join("vault.db");
    let setup = Handle::create(
        &path,
        SetClock::at(1_795_687_200_000),
        "park-transfer-unlink",
        "Sam Park",
    )
    .expect("scratch vault founds");
    let account_id = "019a1111-1111-7111-8111-cccccccccccc";
    let other_account_id = "019a1111-1111-7111-8111-ffffffffffff";
    let a_id = "019a1111-1111-7111-8111-dddddddddddd";
    let b_id = "019a1111-1111-7111-8111-eeeeeeeeeeee";
    for (command, input) in [
        (
            "account.add",
            json!({"id":account_id,"title":"Transfer account","type":"checking","currency":"USD"}),
        ),
        (
            "account.add",
            json!({"id":other_account_id,"title":"Destination account","type":"savings","currency":"USD"}),
        ),
        (
            "txn.add",
            json!({"id":a_id,"account_id":account_id,"posted_on":"2026-11-28","amount_minor":-2500,"title":"Transfer out"}),
        ),
        (
            "txn.add",
            json!({"id":b_id,"account_id":other_account_id,"posted_on":"2026-11-28","amount_minor":2500,"title":"Transfer in"}),
        ),
        ("txn.link_transfer", json!({"id":a_id,"other_id":b_id})),
    ] {
        let ran = setup.run(command, input).expect("setup command runs");
        assert!(ran.ok, "{command}: {ran:?}");
    }
    drop(setup);

    let mut session = shadow(&path);
    let found = session.call("find", &json!({"kind":"transaction","text":"Transfer out"}));
    assert!(
        found["text"]
            .as_str()
            .is_some_and(|text| text.contains("Transfer out")),
        "{found}"
    );
    let transfer = Reader::open(&path)
        .expect("reader opens")
        .run(
            &centraid_domain::apps::money::TXN_TRANSFER,
            &Args::new().text("txn", a_id),
        )
        .expect("registered transfer read succeeds")
        .rows
        .into_iter()
        .next()
        .expect("typed transfer pair exists");
    assert_eq!(
        (transfer.a_id.as_str(), transfer.b_id.as_str()),
        (a_id, b_id)
    );

    let unlinked = session.call("do", &json!({"verb":"unlink","rows":"@1"}));
    assert!(unlinked["effect"].get("error").is_none(), "{unlinked}");
    assert!(session.take_drift().is_empty(), "transfer unlink drift");
    let pairs = Reader::open(&path)
        .expect("reader opens")
        .run(
            &centraid_domain::apps::money::TXN_TRANSFER,
            &Args::new().text("txn", a_id),
        )
        .expect("typed transfer read after unlink succeeds")
        .rows;
    assert!(
        pairs.is_empty(),
        "unlink removes the actual pair: {pairs:?}"
    );

    let next = session.user("Undo that transfer unlink.");
    assert!(!next["ends_turn"].as_bool().unwrap_or(false), "{next}");
    let undone = session.call("do", &json!({"verb":"undo"}));
    assert!(
        undone["text"]
            .as_str()
            .is_some_and(|text| text.contains("undone")),
        "{undone}"
    );
    assert!(
        session.take_drift().is_empty(),
        "transfer unlink Undo drift"
    );
    let pair = Reader::open(&path)
        .expect("reader opens")
        .run(
            &centraid_domain::apps::money::TXN_TRANSFER,
            &Args::new().text("txn", a_id),
        )
        .expect("typed transfer read after Undo succeeds")
        .rows
        .into_iter()
        .next()
        .expect("Undo restores the same transfer pair");
    assert_eq!((pair.a_id.as_str(), pair.b_id.as_str()), (a_id, b_id));
}

#[test]
fn document_body_edit_refuses_if_the_loaded_world_title_is_already_stale() {
    let dir = tempfile::tempdir().expect("temporary vault directory");
    let path = dir.path().join("vault.db");
    let setup = Handle::create(
        &path,
        SetClock::at(1_795_687_200_000),
        "park-document-body-stale-world",
        "Sam Park",
    )
    .expect("scratch vault founds");
    let doc_id = "019a1111-1111-7111-8111-171717171717";
    let created = setup
        .run(
            "document.create_text",
            json!({"id":doc_id,"title":"Title seen by session","body_text":"original body"}),
        )
        .expect("document creation executes");
    assert!(created.ok, "{created:?}");
    drop(setup);

    let mut session = shadow(&path);
    let found = session.call(
        "find",
        &json!({"kind":"document","text":"Title seen by session"}),
    );
    assert!(
        found["text"]
            .as_str()
            .is_some_and(|text| text.contains("Title seen by session"))
    );

    let concurrent = Handle::open(
        &path,
        SetClock::at(1_795_687_205_000),
        "park-document-body-stale-world-concurrent",
    )
    .expect("second handle opens the same vault");
    let renamed = concurrent
        .run(
            "document.edit",
            json!({
                "id":doc_id,
                "title":"Renamed elsewhere",
                "expected_rev": Reader::open(&path)
                    .expect("reader opens")
                    .run(
                        &centraid_domain::apps::entity::REVISION_HEAD,
                        &Args::new().text("id", doc_id),
                    )
                    .expect("revision head read succeeds")
                    .rows
                    .into_iter()
                    .next()
                    .expect("document has a revision head")
                    .seq
            }),
        )
        .expect("concurrent title edit executes");
    assert!(renamed.ok, "{renamed:?}");
    drop(concurrent);

    let refused = session.call(
        "edit",
        &json!({"rows":"@1","args":{"name":"Assistant title","body_text":"assistant body"}}),
    );
    assert!(refused["effect"].get("error").is_some(), "{refused}");
    assert!(
        session.take_drift().is_empty(),
        "stale-world refusal wrote nothing"
    );
    let detail = Reader::open(&path)
        .expect("reader opens")
        .run(
            &centraid_domain::apps::docs::BY_ID,
            &Args::new().text("id", doc_id),
        )
        .expect("typed document read succeeds")
        .rows
        .into_iter()
        .next()
        .expect("document remains live");
    assert_eq!(detail.title, "Renamed elsewhere");
    assert_eq!(detail.body_text.as_deref(), Some("original body"));
}

#[test]
fn parked_document_body_edit_confirms_with_one_guarded_undo_receipt() {
    let dir = tempfile::tempdir().expect("temporary vault directory");
    let path = dir.path().join("vault.db");
    let setup = Handle::create(
        &path,
        SetClock::at(1_795_687_200_000),
        "park-document-body-confirm",
        "Sam Park",
    )
    .expect("scratch vault founds");
    let doc_id = "019a1111-1111-7111-8111-181818181818";
    let created = setup
        .run(
            "document.create_text",
            json!({"id":doc_id,"title":"Body edit","body_text":"before"}),
        )
        .expect("document creation executes");
    assert!(created.ok, "{created:?}");
    drop(setup);

    let mut session = park(&path);
    let found = session.call("find", &json!({"kind":"document","text":"Body edit"}));
    assert!(
        found["text"]
            .as_str()
            .is_some_and(|text| text.contains("Body edit"))
    );
    let parked = session.call("edit", &json!({"rows":"@1","args":{"body_text":"after"}}));
    assert!(parked["effect"].get("error").is_none(), "{parked}");
    let ended = session.call(
        "ask",
        &json!({"question":"Confirm the document edit?","options":[]}),
    );
    assert!(ended["ends_turn"].as_bool().unwrap_or(false), "{ended}");
    let pending_id = session
        .pending()
        .expect("turn end exposes the pending write")
        .id
        .clone();
    let confirmation = session.confirm(&pending_id);
    let centraid_assist::native::park::Confirmed::Done { undo, .. } = confirmation else {
        panic!("the parked body edit should commit atomically: {confirmation:?}");
    };
    assert_eq!(undo.len(), 1, "the confirmed edit returns its Undo receipt");
    let detail = Reader::open(&path)
        .expect("reader opens")
        .run(
            &centraid_domain::apps::docs::BY_ID,
            &Args::new().text("id", doc_id),
        )
        .expect("typed document detail read succeeds")
        .rows
        .into_iter()
        .next()
        .expect("document remains present");
    assert_eq!(detail.body_text.as_deref(), Some("after"));
}

#[test]
fn two_parked_body_edits_to_one_document_commit_as_one_undoable_change() {
    let dir = tempfile::tempdir().expect("temporary vault directory");
    let path = dir.path().join("vault.db");
    let setup = Handle::create(
        &path,
        SetClock::at(1_795_687_200_000),
        "park-document-body-multiple",
        "Sam Park",
    )
    .expect("scratch vault founds");
    let doc_id = "019a1111-1111-7111-8111-191919191919";
    let created = setup
        .run(
            "document.create_text",
            json!({"id":doc_id,"title":"Body edit","body_text":"original"}),
        )
        .expect("document creation executes");
    assert!(created.ok, "{created:?}");
    drop(setup);

    let mut session = park(&path);
    let found = session.call("find", &json!({"kind":"document","text":"Body edit"}));
    assert!(
        found["text"]
            .as_str()
            .is_some_and(|text| text.contains("Body edit"))
    );
    let first = session.call(
        "edit",
        &json!({"rows":"@1","args":{"body_text":"intermediate"},"more":true}),
    );
    assert!(first["effect"].get("error").is_none(), "{first}");
    let second = session.call("edit", &json!({"rows":"@1","args":{"body_text":"final"}}));
    assert!(second["effect"].get("error").is_none(), "{second}");
    let ended = session.call(
        "ask",
        &json!({"question":"Confirm both document edits?","options":[]}),
    );
    assert!(ended["ends_turn"].as_bool().unwrap_or(false), "{ended}");
    let pending = session.pending().expect("pending write exists");
    assert_eq!(pending.steps.len(), 2);
    let pending_id = pending.id.clone();
    let confirmation = session.confirm(&pending_id);
    let centraid_assist::native::park::Confirmed::Done { undo, .. } = confirmation else {
        panic!("both parked edits should commit together: {confirmation:?}");
    };
    assert_eq!(
        undo.len(),
        2,
        "both committed steps provide actual receipts"
    );
    let detail = Reader::open(&path)
        .expect("reader opens")
        .run(
            &centraid_domain::apps::docs::BY_ID,
            &Args::new().text("id", doc_id),
        )
        .expect("typed document detail read succeeds")
        .rows
        .into_iter()
        .next()
        .expect("document remains present");
    assert_eq!(detail.body_text.as_deref(), Some("final"));
}

#[test]
fn document_body_edit_matches_world_and_one_undo_restores_the_original_text() {
    let dir = tempfile::tempdir().expect("temporary vault directory");
    let path = dir.path().join("vault.db");
    let setup = Handle::create(
        &path,
        SetClock::at(1_795_687_200_000),
        "park-document-body-shadow",
        "Sam Park",
    )
    .expect("scratch vault founds");
    let doc_id = "019a1111-1111-7111-8111-202020202020";
    let created = setup
        .run(
            "document.create_text",
            json!({"id":doc_id,"title":"Editable text","body_text":"before"}),
        )
        .expect("document creation executes");
    assert!(created.ok, "{created:?}");
    drop(setup);

    let mut session = shadow(&path);
    let found = session.call("find", &json!({"kind":"document","text":"Editable text"}));
    assert!(
        found["text"]
            .as_str()
            .is_some_and(|text| text.contains("Editable text"))
    );
    let edited = session.call(
        "edit",
        &json!({"rows":"@1","args":{"name":"Edited heading","body_text":"after"}}),
    );
    assert!(edited["effect"].get("error").is_none(), "{edited}");
    assert!(
        session.take_drift().is_empty(),
        "body edit projection drift"
    );
    let detail = Reader::open(&path)
        .expect("reader opens")
        .run(
            &centraid_domain::apps::docs::BY_ID,
            &Args::new().text("id", doc_id),
        )
        .expect("typed detail read succeeds")
        .rows
        .into_iter()
        .next()
        .expect("document remains present");
    assert_eq!(detail.title, "Edited heading");
    assert_eq!(detail.body_text.as_deref(), Some("after"));

    session.user("Undo that document body edit.");
    let undone = session.call("do", &json!({"verb":"undo"}));
    assert!(
        undone["text"]
            .as_str()
            .is_some_and(|text| text.contains("undone")),
        "{undone}"
    );
    assert!(
        session.take_drift().is_empty(),
        "body edit Undo projection drift"
    );
    let restored = Reader::open(&path)
        .expect("reader opens")
        .run(
            &centraid_domain::apps::docs::BY_ID,
            &Args::new().text("id", doc_id),
        )
        .expect("typed detail read after Undo succeeds")
        .rows
        .into_iter()
        .next()
        .expect("document remains present after Undo");
    assert_eq!(restored.title, "Editable text");
    assert_eq!(restored.body_text.as_deref(), Some("before"));
}

#[test]
fn unchanged_document_body_is_a_noop() {
    let dir = tempfile::tempdir().expect("temporary vault directory");
    let path = dir.path().join("vault.db");
    let setup = Handle::create(
        &path,
        SetClock::at(1_795_687_200_000),
        "park-document-body-noop",
        "Sam Park",
    )
    .expect("scratch vault founds");
    let doc_id = "019a1111-1111-7111-8111-212121212121";
    let created = setup
        .run(
            "document.create_text",
            json!({"id":doc_id,"title":"Same text","body_text":"unchanged"}),
        )
        .expect("document creation executes");
    assert!(created.ok, "{created:?}");
    drop(setup);

    let mut session = shadow(&path);
    let found = session.call("find", &json!({"kind":"document","text":"Same text"}));
    assert!(
        found["text"]
            .as_str()
            .is_some_and(|text| text.contains("Same text"))
    );
    let no_op = session.call(
        "edit",
        &json!({"rows":"@1","args":{"body_text":"unchanged"}}),
    );
    assert!(no_op["effect"].get("error").is_none(), "{no_op}");
    assert!(
        no_op["text"]
            .as_str()
            .is_some_and(|text| text.contains("already")),
        "{no_op}"
    );
    assert!(session.take_drift().is_empty(), "no-op body edit drift");
    let detail = Reader::open(&path)
        .expect("reader opens")
        .run(
            &centraid_domain::apps::docs::BY_ID,
            &Args::new().text("id", doc_id),
        )
        .expect("typed detail read succeeds")
        .rows
        .into_iter()
        .next()
        .expect("document remains present");
    assert_eq!(detail.body_text.as_deref(), Some("unchanged"));
}

#[test]
fn imported_text_derivative_mismatch_refuses_body_edit_without_changing_the_document() {
    let dir = tempfile::tempdir().expect("temporary vault directory");
    let path = dir.path().join("vault.db");
    let setup = Handle::create(
        &path,
        SetClock::at(1_795_687_200_000),
        "park-document-body-derivative-mismatch",
        "Sam Park",
    )
    .expect("scratch vault founds");
    let doc_id = "019a1111-1111-7111-8111-222222222222";
    let source = b"original imported bytes";
    let (hash, size) = setup.keep(source).expect("source bytes are stored");
    let staged = setup
        .run("blob.stage", json!({"hash":hash,"size":size}))
        .expect("source blob is staged");
    assert!(staged.ok, "{staged:?}");
    let imported = setup
        .run(
            "document.add",
            json!({
                "id":doc_id,
                "title":"Imported PDF",
                "blob":hash,
                "media_type":"text/plain",
                "text":"extracted text that differs from the original bytes"
            }),
        )
        .expect("document import executes");
    assert!(imported.ok, "{imported:?}");
    drop(setup);

    let mut session = shadow(&path);
    let found = session.call("find", &json!({"kind":"document","text":"Imported PDF"}));
    assert!(
        found["text"]
            .as_str()
            .is_some_and(|text| text.contains("Imported PDF"))
    );
    let refused = session.call(
        "edit",
        &json!({"rows":"@1","args":{"body_text":"replacement text"}}),
    );
    assert!(refused["effect"].get("error").is_some(), "{refused}");
    assert!(
        session.take_drift().is_empty(),
        "rejected imported-text edit must not write"
    );
    let detail = Reader::open(&path)
        .expect("reader opens")
        .run(
            &centraid_domain::apps::docs::BY_ID,
            &Args::new().text("id", doc_id),
        )
        .expect("typed detail read succeeds")
        .rows
        .into_iter()
        .next()
        .expect("document remains present");
    assert_eq!(detail.blob, hash);
    assert_eq!(
        detail.body_text.as_deref(),
        Some("extracted text that differs from the original bytes")
    );
}
