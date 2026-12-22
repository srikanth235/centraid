use centraid_domain::apps::notes::TAGS;
use centraid_domain::read::Args;
use serde_json::json;

use crate::promise_support::{command, last, open, phone, push, read, rendered, send, tap};

#[test]
fn a_row_menus_select_picks_that_row_on_every_list_page() {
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
    let account = id_of(
        "account.add",
        json!({ "title": "Checking", "type": "checking", "currency": "USD" }),
        "account",
    );
    let txn = id_of(
        "txn.add",
        json!({ "account_id": account, "posted_on": "2026-11-24", "amount_minor": -8450, "title": "Market Fresh" }),
        "txn",
    );
    for (page, row) in [
        (format!("notes/notebook/{notebook}"), format!("note/{note}")),
        ("notes/journal".to_owned(), format!("journal/{entry}")),
        (format!("notes/tag/{tag}"), format!("note/{note}")),
        (format!("docs/folder/{folder}"), format!("doc/{lease}")),
        ("docs/folders".to_owned(), format!("doc/{loose}")),
        ("docs".to_owned(), format!("doc/{lease}")),
        ("money".to_owned(), format!("row/{txn}")),
    ] {
        open(&handle, "home");
        let shown = push(&handle, &page);
        let select = format!("{row}/menu/select");
        assert!(rendered(&shown).contains(&select), "{}", rendered(&shown));
        let shown = last(send(&handle, &shown, tap(&select)));
        let bar = shown
            .room
            .as_ref()
            .and_then(|room| room.selection.clone())
            .expect("a selection bar");
        assert!(bar.on, "{page}");
        assert_eq!(bar.count, 1, "{page}");
        assert!(
            bar.actions
                .iter()
                .any(|item| item.selector_id == "selection/trash" && item.enabled),
            "{page}"
        );
    }
}
