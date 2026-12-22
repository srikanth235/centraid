use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::notes::TAGS;
use centraid_domain::read::Args;
use serde_json::json;

use crate::promise_support::{command, last, open, phone, push, read, rendered, send, tap};

#[test]
fn a_row_menus_select_starts_selection_on_the_notebook_journal_tag_and_folder_pages() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "row-select");
    let id_of = |name: &str, input, key: &str| {
        command(&handle, name, input, key)["id"]
            .as_str()
            .expect("an id")
            .to_owned()
    };
    let notebook = id_of(
        "container.create",
        json!({ "kind": "notebook", "title": "Trips" }),
        "notebook",
    );
    let folder = id_of(
        "container.create",
        json!({ "kind": "folder", "title": "Papers" }),
        "folder",
    );
    let note = id_of(
        "note.create",
        json!({ "title": "Packing", "body": "Boots", "notebook_id": notebook }),
        "note",
    );
    let entry = id_of(
        "note.create",
        json!({ "title": "", "body": "Rain", "journal_on": "2026-11-26", "mood": "calm" }),
        "entry",
    );
    let lease = id_of(
        "document.create_text",
        json!({ "title": "Lease", "folder_id": folder }),
        "lease",
    );
    let loose = id_of("document.create_text", json!({ "title": "Deed" }), "loose");
    command(
        &handle,
        "tag.add",
        json!({ "ids": [note], "label": "travel" }),
        "tag",
    );
    let tag = read(&handle, &TAGS, &Args::new())[0].id.clone();
    for (page, row, picked) in [
        (
            format!("notes/notebook/{notebook}"),
            format!("note/{note}"),
            1,
        ),
        ("notes/journal".to_owned(), format!("journal/{entry}"), 1),
        (format!("notes/tag/{tag}"), format!("note/{note}"), 1),
        (format!("docs/folder/{folder}"), format!("doc/{lease}"), 0),
        ("docs/folders".to_owned(), format!("doc/{loose}"), 0),
    ] {
        open(&handle, "notes");
        let shown = push(&handle, &page);
        let select = format!("{row}/menu/select");
        assert!(rendered(&shown).contains(&select), "{}", rendered(&shown));
        let shown = last(send(&handle, &shown, tap(&select)));
        let selection = |shown: &wire::RoomShown| {
            shown
                .room
                .as_ref()
                .and_then(|room| room.selection.clone())
                .expect("a selection bar")
        };
        let mut bar = selection(&shown);
        assert!(bar.on, "{page}");
        assert_eq!(bar.count, picked, "{page}");
        if picked == 0 {
            let shown = last(send(&handle, &shown, tap(&row)));
            bar = selection(&shown);
        }
        assert_eq!(bar.count, 1, "{page}");
        for action in ["selection/organize", "selection/trash", "selection/star"] {
            assert!(
                bar.actions.iter().any(|item| item.selector_id == action),
                "{page}: {action}"
            );
        }
    }
}
