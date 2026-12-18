use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::entity as entity_reads;
use centraid_domain::read::Args;
use serde_json::json;

use super::promise_support::{command, open, phone, push, read, rendered};

#[test]
fn a_transaction_lists_and_previews_its_earlier_versions() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "txn-versions");
    let account = command(
        &handle,
        "account.add",
        json!({ "title": "Checking", "type": "checking", "currency": "USD" }),
        "account",
    )["id"]
        .as_str()
        .expect("account id")
        .to_owned();
    let txn = command(
        &handle,
        "txn.add",
        json!({ "account_id": account, "posted_on": "2026-11-26", "amount_minor": -1250, "title": "Espresso" }),
        "txn",
    )["id"]
        .as_str()
        .expect("txn id")
        .to_owned();
    command(
        &handle,
        "txn.edit",
        json!({ "id": txn, "title": "Third Wave Coffee" }),
        "edit",
    );

    let detail = rendered(&open(&handle, &format!("money/txn/{txn}")));
    assert!(detail.contains("Earlier versions"), "{detail}");

    let page = rendered(&push(&handle, &format!("money/txn/{txn}/versions")));
    assert!(!page.contains("Couldn’t read this"), "{page}");
    assert!(page.contains("Espresso"), "{page}");
    assert!(
        page.contains("#version/current \"") && page.contains("meta=\"Third Wave Coffee"),
        "{page}"
    );

    let seq = read(
        &handle,
        &entity_reads::EARLIER_VERSIONS,
        &Args::new().text("id", &txn),
    )[0]
    .seq;
    let preview = rendered(&push(&handle, &format!("money/txn/{txn}/versions/{seq}")));
    assert!(!preview.contains("Couldn’t read this"), "{preview}");
}

fn rows(shown: &wire::RoomShown) -> Vec<&wire::RoomRow> {
    fn walk<'a>(blocks: &'a [wire::RoomBlock], found: &mut Vec<&'a wire::RoomRow>) {
        for block in blocks {
            match &block.kind {
                Some(wire::room_block::Kind::Row(row)) => found.push(row),
                Some(wire::room_block::Kind::Section(section)) => walk(&section.blocks, found),
                _ => {}
            }
        }
    }
    let room = shown.room.as_ref().expect("room");
    let Some(wire::room::State::Ready(ready)) = &room.state else {
        panic!("not ready: {room:?}");
    };
    let mut found = Vec::new();
    walk(&ready.blocks, &mut found);
    found
}

#[test]
fn every_row_of_a_versions_page_reads_its_title_strongly() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "txn-versions-strong");
    let account = command(
        &handle,
        "account.add",
        json!({ "title": "Checking", "type": "checking", "currency": "USD" }),
        "account",
    )["id"]
        .as_str()
        .expect("account id")
        .to_owned();
    let txn = command(
        &handle,
        "txn.add",
        json!({ "account_id": account, "posted_on": "2026-11-26", "amount_minor": -1250, "title": "Espresso" }),
        "txn",
    )["id"]
        .as_str()
        .expect("txn id")
        .to_owned();
    command(
        &handle,
        "txn.edit",
        json!({ "id": txn, "title": "Third Wave Coffee" }),
        "edit",
    );

    let page = push(&handle, &format!("money/txn/{txn}/versions"));
    let listed = rows(&page);
    assert!(
        listed.len() >= 2,
        "the current row and an earlier one: {}",
        rendered(&page)
    );
    assert!(
        listed.iter().all(|row| row.title_strong),
        "{}",
        rendered(&page)
    );
}
