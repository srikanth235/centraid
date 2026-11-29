use centraid_assist::native::{Flags, park::Writes};
use centraid_domain::apps::docs;
use centraid_domain::read::{Args, Reader};
use centraid_nativetools::vaultio::{Handle, SetClock, open_session};
use serde_json::json;

const ROOT: &str = "019a7777-7777-7777-8777-aaaaaaaaaaaa";
const NESTED: &str = "019a7777-7777-7777-8777-bbbbbbbbbbbb";
const DIRECT_DOC: &str = "019a7777-7777-7777-8777-cccccccccccc";
const NESTED_DOC: &str = "019a7777-7777-7777-8777-dddddddddddd";
const PRIOR_TRASH: &str = "019a7777-7777-7777-8777-eeeeeeeeeeee";
const NOW: &str = "2026-11-29T10:30:00";

fn doc(path: &std::path::Path, id: &str) -> Option<docs::DocDetail> {
    Reader::open(path)
        .expect("typed reader opens")
        .run(&docs::BY_ID, &Args::new().text("id", id))
        .expect("registered document detail read succeeds")
        .rows
        .into_iter()
        .next()
}

#[test]
fn folder_trash_and_undo_match_nested_vault_members_and_keep_prior_trash_untouched() {
    let dir = tempfile::tempdir().expect("temporary vault directory");
    let path = dir.path().join("vault.db");
    let setup = Handle::create(
        &path,
        SetClock::at(1_795_773_000_000),
        "park-container-trash-shadow",
        "Sam Park",
    )
    .expect("scratch vault founds");
    for (id, title, parent) in [(ROOT, "Tax files", None), (NESTED, "2026", Some(ROOT))] {
        let mut input = json!({"id":id,"kind":"folder","title":title});
        if let Some(parent) = parent {
            input["parent"] = json!(parent);
        }
        setup
            .must("container.create", input)
            .expect("folder creates");
    }
    for (id, title, folder) in [
        (DIRECT_DOC, "Return", ROOT),
        (NESTED_DOC, "Receipt", NESTED),
        (PRIOR_TRASH, "Earlier receipt", ROOT),
    ] {
        setup
            .must(
                "document.create_text",
                json!({"id":id,"title":title,"body_text":"proof","folder_id":folder}),
            )
            .expect("document creates in its folder");
    }
    setup
        .must("entity.trash", json!({"id":PRIOR_TRASH}))
        .expect("the older document is already trashed independently");
    drop(setup);

    let mut session = open_session(
        &path,
        NOW.parse().expect("clock parses"),
        "Sam Park",
        Flags {
            writes: Writes::Shadow,
            ..Flags::default()
        },
    )
    .expect("Shadow session opens");
    let folder = session.call("find", &json!({"kind":"folder","text":"Tax files"}));
    assert!(
        folder["text"]
            .as_str()
            .is_some_and(|text| text.contains("Tax files")),
        "the folder is selected through normal find: {folder}"
    );
    let delete = session.call("do", &json!({"verb":"delete","rows":"@1"}));
    assert!(
        delete["text"]
            .as_str()
            .is_some_and(|text| !text.starts_with("error:")),
        "folder deletion follows the reachable generic delete action: {delete}"
    );
    let delete_drift = session.take_drift();
    assert!(
        delete_drift.is_empty(),
        "folder cascade Shadow drift: {delete_drift:#?}"
    );
    assert!(
        doc(&path, DIRECT_DOC).is_none(),
        "direct document followed the folder to trash"
    );
    assert!(
        doc(&path, NESTED_DOC).is_none(),
        "nested document followed its nested folder"
    );
    assert!(
        doc(&path, PRIOR_TRASH).is_none(),
        "the independently trashed document remains absent"
    );

    let started = session.user("Undo the folder deletion.");
    assert!(
        !started["ends_turn"].as_bool().unwrap_or(false),
        "Undo starts a normal turn: {started}"
    );
    let undone = session.call("do", &json!({"verb":"undo"}));
    assert!(
        undone["text"]
            .as_str()
            .is_some_and(|text| !text.starts_with("error:")),
        "Undo restores the same container cascade: {undone}"
    );
    let undo_drift = session.take_drift();
    assert!(
        undo_drift.is_empty(),
        "folder restore Shadow drift: {undo_drift:#?}"
    );
    assert_eq!(
        doc(&path, DIRECT_DOC)
            .expect("direct doc restored")
            .parent_id
            .as_deref(),
        Some(ROOT)
    );
    assert_eq!(
        doc(&path, NESTED_DOC)
            .expect("nested doc restored")
            .parent_id
            .as_deref(),
        Some(NESTED)
    );
    assert!(
        doc(&path, PRIOR_TRASH).is_none(),
        "Undo leaves independently trashed content in trash"
    );
}
