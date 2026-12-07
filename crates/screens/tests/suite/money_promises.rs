//! What Money owes a member who edits: a stale save is refused and the concurrent change stays,
//! a fresh save is one Undo, clearing a transaction's splits is one Undo, a category rename is
//! refused when stale and undoes, trashing from a page returns to the list with Undo, an earlier
//! version opens read-only and only "Restore this version" restores it, and new-account and
//! checkpoint forms keep their drafts.

use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use centraid_domain::apps::money as money_reads;
use centraid_domain::read::Args;
use serde_json::json;

use super::promise_support::{
    command, last, open_tab, phone, push, read, rendered, send, tap, text_change,
};

const CHECKING: &str = "01900000-0000-7000-8000-000000000101";
const GROCERIES: &str = "01900000-0000-7000-8000-000000000201";
const DINING: &str = "01900000-0000-7000-8000-000000000202";
const TXN_GROCERY: &str = "01900000-0000-7000-8000-000000000301";
const TXN_SALARY: &str = "01900000-0000-7000-8000-000000000302";
const TXN_SPLIT: &str = "01900000-0000-7000-8000-000000000303";

fn world(dir: &std::path::Path) -> Handle {
    let handle = phone(dir, "money-rooms");
    command(
        &handle,
        "account.add",
        json!({
            "id": CHECKING, "title": "Checking", "type": "checking", "currency": "USD",
            "opening_minor": 250_000, "opening_on": "2026-01-01"
        }),
        "seed-checking",
    );
    command(
        &handle,
        "category.add",
        json!({ "id": GROCERIES, "title": "Groceries" }),
        "seed-groceries",
    );
    command(
        &handle,
        "category.add",
        json!({ "id": DINING, "title": "Dining" }),
        "seed-dining",
    );
    command(
        &handle,
        "txn.add",
        json!({
            "id": TXN_GROCERY, "account_id": CHECKING, "posted_on": "2026-11-24",
            "amount_minor": -8450, "title": "Market Fresh", "category_id": GROCERIES,
            "memo": "Weekly produce"
        }),
        "seed-grocery",
    );
    command(
        &handle,
        "txn.add",
        json!({
            "id": TXN_SALARY, "account_id": CHECKING, "posted_on": "2026-11-15",
            "amount_minor": 420_000, "title": "Payroll"
        }),
        "seed-salary",
    );
    command(
        &handle,
        "txn.add",
        json!({
            "id": TXN_SPLIT, "account_id": CHECKING, "posted_on": "2026-11-20",
            "amount_minor": -6000, "title": "Corner Co-op",
            "splits": [
                { "category_id": GROCERIES, "amount_minor": -4000 },
                { "category_id": DINING, "amount_minor": -2000 }
            ]
        }),
        "seed-split",
    );
    handle
}

fn int_change(selector: &str, seq: u64, value: i64) -> wire::room_event::Kind {
    wire::room_event::Kind::Change(wire::RoomChange {
        selector_id: selector.to_owned(),
        seq,
        value: Some(wire::room_change::Value::Integer(value)),
    })
}

fn txn(handle: &Handle, id: &str) -> money_reads::TxnDetail {
    read(handle, &money_reads::TXN_BY_ID, &Args::new().text("id", id)).remove(0)
}

fn category_title(handle: &Handle, id: &str) -> String {
    read(handle, &money_reads::CATEGORIES, &Args::new())
        .into_iter()
        .find(|category| category.id == id)
        .expect("the category")
        .title
}

fn status_of(shown: &wire::RoomShown) -> wire::RoomStatusLine {
    shown
        .room
        .as_ref()
        .and_then(|room| room.status_line.clone())
        .expect("a status line")
}

#[test]
fn a_stale_transaction_save_is_refused_and_a_fresh_one_is_one_undo() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = world(dir.path());
    let key = format!("money/txn/{TXN_SALARY}/edit");

    let stale = open_tab(&handle, &key, "home");
    send(
        &handle,
        &stale,
        text_change("field/title", 1, "My draft title"),
    );
    send(&handle, &stale, int_change("field/amount", 1, 430_000));
    command(
        &handle,
        "entity.retitle",
        json!({ "id": TXN_SALARY, "title": "Concurrent title" }),
        "concurrent-title-edit",
    );
    let refused = last(send(&handle, &stale, tap("form/save")));
    assert!(status_of(&refused).refused);
    let unchanged = txn(&handle, TXN_SALARY);
    assert_eq!(unchanged.title, "Concurrent title");
    assert_eq!(unchanged.amount_minor, 420_000);

    let fresh = open_tab(&handle, &key, "home");
    send(
        &handle,
        &fresh,
        text_change("field/title", 1, "Saved title"),
    );
    send(&handle, &fresh, int_change("field/amount", 1, 430_000));
    let saved = last(send(&handle, &fresh, tap("form/save")));
    let status = status_of(&saved);
    assert!(!status.refused);
    assert_eq!(status.action_label, "Undo");
    let changed = txn(&handle, TXN_SALARY);
    assert_eq!(
        (changed.title.as_str(), changed.amount_minor),
        ("Saved title", 430_000)
    );

    send(&handle, &saved, tap(&status.action_selector_id));
    let reverted = txn(&handle, TXN_SALARY);
    assert_eq!(
        (reverted.title.as_str(), reverted.amount_minor),
        ("Concurrent title", 420_000)
    );
}

#[test]
fn clearing_every_split_is_one_save_and_one_undo_and_an_untouched_form_changes_none() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = world(dir.path());
    let key = format!("money/txn/{TXN_SPLIT}/edit");
    let splits = || {
        read(
            &handle,
            &money_reads::TXN_SPLITS,
            &Args::new().text("txn", TXN_SPLIT),
        )
    };
    let before = splits();
    assert_eq!(before.len(), 2);

    let untouched = open_tab(&handle, &key, "home");
    let saved = last(send(&handle, &untouched, tap("form/save")));
    assert_eq!(splits(), before, "an untouched split collection is omitted");
    let status = status_of(&saved);
    assert!(status.action_label.is_empty() && status.action_selector_id.is_empty());

    let form = open_tab(&handle, &key, "home");
    send(&handle, &form, tap("split/1/remove"));
    send(&handle, &form, tap("split/0/remove"));
    let saved = last(send(&handle, &form, tap("form/save")));
    assert!(
        splits().is_empty(),
        "an intentional empty collection clears all parts"
    );
    let status = status_of(&saved);
    assert_eq!(status.action_label, "Undo");

    send(&handle, &saved, tap(&status.action_selector_id));
    assert_eq!(splits(), before, "one Undo restores the exact prior parts");
}

#[test]
fn a_stale_category_rename_is_refused_and_a_fresh_one_undoes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = world(dir.path());

    let categories = open_tab(&handle, "money/categories", "money");
    let edit = last(send(
        &handle,
        &categories,
        tap(&format!("cat/{GROCERIES}/edit")),
    ));
    assert_eq!(
        edit.room.as_ref().map(|room| room.key.clone()),
        Some(format!("money/category/{GROCERIES}/edit"))
    );
    let local = last(send(
        &handle,
        &edit,
        text_change("field/category-name", 1, "Local groceries"),
    ));
    command(
        &handle,
        "entity.retitle",
        json!({ "id": GROCERIES, "title": "Remote groceries" }),
        "concurrent-category-rename",
    );
    let refused = last(send(&handle, &local, tap("form/save")));
    let status = status_of(&refused);
    assert!(status.refused);
    assert!(status.sentence.contains("changed somewhere else"));
    assert!(rendered(&refused).contains("Local groceries"));
    assert_eq!(category_title(&handle, GROCERIES), "Remote groceries");

    let fresh = open_tab(
        &handle,
        &format!("money/category/{GROCERIES}/edit"),
        "money",
    );
    let edited = last(send(
        &handle,
        &fresh,
        text_change("field/category-name", 1, "Groceries renamed"),
    ));
    let saved = last(send(&handle, &edited, tap("form/save")));
    let status = status_of(&saved);
    assert_eq!(status.action_label, "Undo");
    assert_eq!(category_title(&handle, GROCERIES), "Groceries renamed");
    send(&handle, &saved, tap(&status.action_selector_id));
    assert_eq!(
        category_title(&handle, GROCERIES),
        "Remote groceries",
        "one Undo restores the value observed when the fresh form opened"
    );
}

#[test]
fn trashing_a_transaction_from_its_page_returns_to_the_list_with_undo() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = world(dir.path());
    let activity = open_tab(&handle, "money", "home");
    let detail = push(&handle, &format!("money/txn/{TXN_GROCERY}"));
    let shown = last(send(&handle, &detail, tap("footer/trash")));
    assert_eq!(shown.instance, activity.instance, "the list is shown again");
    let status = status_of(&shown);
    assert!(!status.refused);
    assert_eq!(status.action_label, "Undo");
    let mut room = shown.room.clone().expect("the list");
    room.status_line = None;
    assert!(!centraid_screens::room::snapshot::render(&room).contains("Market Fresh"));

    send(&handle, &shown, tap(&status.action_selector_id));
    assert!(rendered(&open_tab(&handle, "money", "home")).contains("Market Fresh"));
}

#[test]
fn an_earlier_version_opens_read_only_and_only_restore_this_version_restores_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = world(dir.path());
    let before = txn(&handle, TXN_GROCERY).title;
    command(
        &handle,
        "entity.retitle",
        json!({ "id": TXN_GROCERY, "title": "Corner shop" }),
        "retitle-grocery",
    );
    let list = push(&handle, &format!("money/txn/{TXN_GROCERY}/versions"));
    let listed = rendered(&list);
    assert!(listed.contains("Current"), "{listed}");
    assert!(!listed.contains("member"), "{listed}");

    let preview = last(send(&handle, &list, tap("version/1")));
    let room = preview.room.as_ref().expect("the version");
    assert_eq!(room.key, format!("money/txn/{TXN_GROCERY}/versions/1"));
    let shown = rendered(&preview);
    assert!(shown.contains(&before), "{shown}");
    assert!(shown.contains("Restore this version"), "{shown}");
    assert_eq!(
        txn(&handle, TXN_GROCERY).title,
        "Corner shop",
        "a tap restores nothing"
    );

    let restored = last(send(&handle, &preview, tap("version/restore")));
    assert_eq!(restored.instance, list.instance);
    assert_eq!(txn(&handle, TXN_GROCERY).title, before);
}

#[test]
fn new_account_and_checkpoint_forms_keep_their_drafts_when_reopened() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = world(dir.path());

    let form = open_tab(&handle, "money/account/new", "money");
    send(&handle, &form, text_change("field/title", 1, "Rainy day"));
    send(&handle, &form, text_change("field/currency", 1, "EUR"));
    let text = rendered(&open_tab(&handle, "money/account/new", "money"));
    assert!(text.contains("Rainy day"), "{text}");
    assert!(text.contains("EUR"), "{text}");
    assert!(text.contains("drafted"), "{text}");

    let route = format!("money/account/{CHECKING}/checkpoint");
    let form = open_tab(&handle, &route, "money");
    send(&handle, &form, int_change("field/balance", 1, 98_765));
    let text = rendered(&open_tab(&handle, &route, "money"));
    assert!(text.contains("$987.65"), "{text}");
    assert!(text.contains("drafted"), "{text}");
}
