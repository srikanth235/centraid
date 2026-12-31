use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::entity as entity_reads;
use centraid_domain::read::Args;
use serde_json::json;

use super::promise_support::{
    A_SITTING, clock, command, last, open, phone, phone_at, push, read, rendered, send, tap,
};

#[test]
fn a_transaction_lists_and_previews_its_earlier_versions() {
    let dir = tempfile::tempdir().expect("tempdir");
    let clock = clock();
    let handle = phone_at(dir.path(), "txn-versions", clock.clone());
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
        "transaction.add",
        json!({ "account_id": account, "posted_on": "2026-11-26", "amount": "12.50", "flow": "out", "title": "Espresso" }),
        "txn",
    )["id"]
        .as_str()
        .expect("txn id")
        .to_owned();
    clock.advance_ms(A_SITTING);
    command(
        &handle,
        "transaction.edit",
        json!({ "id": txn, "title": "Third Wave Coffee" }),
        "edit",
    );

    let detail = rendered(&open(&handle, &format!("money/txn/{txn}")));
    assert!(detail.contains("History"), "{detail}");

    let page = rendered(&push(&handle, &format!("money/txn/{txn}/versions")));
    assert!(!page.contains("Couldn’t read this"), "{page}");
    assert!(page.contains("Espresso"), "{page}");
    assert!(
        page.contains("#version/current \"Renamed from “Espresso”\"")
            && page.contains("Added the transaction"),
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
    assert!(
        preview.contains("Read only") && preview.contains("Espresso"),
        "{preview}"
    );

    let shown = push(&handle, &format!("money/txn/{txn}/versions/{seq}"));
    clock.advance_ms(A_SITTING);
    send(&handle, &shown, tap("version/restore"));
    let after = rendered(&open(&handle, &format!("money/txn/{txn}/versions")));
    assert!(
        after.contains("Renamed from “Third Wave Coffee”"),
        "{after}"
    );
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
    let clock = clock();
    let handle = phone_at(dir.path(), "txn-versions-strong", clock.clone());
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
        "transaction.add",
        json!({ "account_id": account, "posted_on": "2026-11-26", "amount": "12.50", "flow": "out", "title": "Espresso" }),
        "txn",
    )["id"]
        .as_str()
        .expect("txn id")
        .to_owned();
    clock.advance_ms(A_SITTING);
    command(
        &handle,
        "transaction.edit",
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

#[test]
fn a_budget_row_and_a_transaction_category_row_open_their_pages() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "money-open-rows");
    let account = command(
        &handle,
        "account.add",
        json!({ "title": "Checking", "type": "checking", "currency": "USD" }),
        "account",
    )["id"]
        .as_str()
        .expect("account id")
        .to_owned();
    let category = command(&handle, "category.add", json!({"title": "Books"}), "books")["id"]
        .as_str()
        .expect("category id")
        .to_owned();
    let txn = command(
        &handle,
        "transaction.add",
        json!({ "account_id": account, "posted_on": "2026-11-26", "amount": "12.50", "flow": "out", "title": "Espresso" }),
        "txn",
    )["id"]
        .as_str()
        .expect("txn id")
        .to_owned();
    command(
        &handle,
        "transaction.categorize",
        json!({"ids": [txn], "category_id": category}),
        "categorize",
    );
    command(
        &handle,
        "budget.set",
        json!({"month": "2026-11", "category_id": category, "amount": "123.45"}),
        "budget",
    );

    let detail = open(&handle, &format!("money/txn/{txn}"));
    let picker = last(send(&handle, &detail, tap("category/set")));
    assert_eq!(
        picker.room.as_ref().expect("room").key,
        format!("money/txn/{txn}/category")
    );

    let budgets = open(&handle, "money/budgets");
    let page = super::room_support::text(&budgets);
    for drawn in [
        "November 2026",
        "trailing=\"$12.50\"",
        "trailing_rest=\"of $123.45\"",
        "bar_bp=1012",
    ] {
        assert!(page.contains(drawn), "{drawn}:\n{page}");
    }
    let target = last(send(
        &handle,
        &budgets,
        tap(&format!("budget/{category}/USD")),
    ));
    assert_eq!(
        target.room.as_ref().expect("room").key,
        format!("money/budget/{category}/2026-11/USD")
    );
}

fn root_text(handle: &centraid_core::Handle, platform: &str) -> String {
    let shown = super::room_support::first(super::room_support::room_call(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: "money".to_owned(),
            root: true,
            platform: platform.to_owned(),
            ..Default::default()
        }),
    ));
    rendered(&shown)
}

#[test]
fn the_totals_note_sits_above_the_review_banner_on_iphone_and_below_it_on_android() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "money-note-order");
    let account = command(
        &handle,
        "account.add",
        json!({ "title": "Amex", "type": "checking", "currency": "USD" }),
        "account",
    )["id"]
        .as_str()
        .expect("account id")
        .to_owned();
    command(
        &handle,
        "transaction.add",
        json!({ "account_id": account, "posted_on": "2026-11-26", "amount": "12.50", "flow": "out", "title": "Espresso", "status": "pending" }),
        "txn",
    );
    let order = |text: &str| {
        let note = text.find("Monthly totals count").expect("the note shows");
        let banner = text.find("To review").expect("the banner shows");
        note < banner
    };
    assert!(order(&root_text(&handle, "ios")));
    assert!(!order(&root_text(&handle, "android")));
}
