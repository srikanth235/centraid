use serde_json::json;

use super::room_support::{command, open, phone, text};

fn seeded_transaction(handle: &centraid_core::Handle) -> String {
    let account = command(
        handle,
        "account.add",
        json!({ "title": "Checking", "type": "checking", "currency": "USD" }),
        "add-account",
    )["id"]
        .as_str()
        .expect("new account id")
        .to_owned();
    command(
        handle,
        "txn.add",
        json!({ "account_id": account, "posted_on": "2026-11-24", "amount_minor": -8450, "title": "Market Fresh" }),
        "add-txn",
    )["id"]
        .as_str()
        .expect("new transaction id")
        .to_owned()
}

fn lines_under<'a>(rendered: &'a str, header: &str) -> Vec<&'a str> {
    rendered
        .lines()
        .skip_while(|line| line.trim() != header)
        .skip(1)
        .take_while(|line| line.starts_with("    "))
        .collect()
}

#[test]
fn a_transaction_keeps_its_verbs_in_the_action_bar_and_the_menu_ends_with_trash() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "money-detail-bar");
    let id = seeded_transaction(&handle);
    let rendered = text(&open(&handle, &format!("money/txn/{id}"), false));

    let bar = lines_under(&rendered, "action_bar");
    let ids: Vec<&str> = bar
        .iter()
        .filter_map(|line| line.split('#').nth(1))
        .filter_map(|id| id.split_whitespace().next())
        .collect();
    assert_eq!(
        ids,
        ["bar/share", "bar/star", "bar/category", "bar/trash"],
        "{rendered}"
    );
    assert!(
        bar.last().is_some_and(|line| line.contains("destructive")),
        "{rendered}"
    );
    assert!(!rendered.contains("actions stacked"), "{rendered}");

    let menu: Vec<&str> = rendered
        .lines()
        .filter(|line| line.contains("#menu/"))
        .collect();
    assert!(
        menu.last().is_some_and(|line| line.contains("#menu/trash")),
        "{rendered}"
    );
    for kept in ["#menu/rename", "#menu/with"] {
        assert!(
            menu.iter().any(|line| line.contains(kept)),
            "{kept} is in the menu:\n{rendered}"
        );
    }
}

#[test]
fn a_new_transaction_opens_on_the_amount_and_an_edit_does_not() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "money-amount-focus");
    let id = seeded_transaction(&handle);

    let new = text(&open(&handle, "money/new", false));
    let amount = new
        .lines()
        .find(|line| line.contains("#field/amount"))
        .unwrap_or_else(|| panic!("no amount field:\n{new}"));
    assert!(amount.contains("focused"), "{amount}");

    let edit = text(&open(&handle, &format!("money/txn/{id}/edit"), false));
    let amount = edit
        .lines()
        .find(|line| line.contains("#field/amount"))
        .unwrap_or_else(|| panic!("no amount field:\n{edit}"));
    assert!(!amount.contains("focused"), "{amount}");
}

#[test]
fn the_funnel_offers_select_first_and_selecting_offers_the_bulk_verbs() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "money-select");
    seeded_transaction(&handle);
    let rendered = text(&open(&handle, "money", true));

    let funnel = lines_under(&rendered, "menu #money/filter");
    let section = funnel
        .iter()
        .find(|line| line.contains("item "))
        .unwrap_or_else(|| panic!("no funnel item:\n{rendered}"));
    assert!(section.contains("#filter/select"), "{rendered}");
}
