use serde_json::json;

use super::room_support::{command, open, phone, text};

fn added(
    handle: &centraid_core::Handle,
    name: &str,
    input: serde_json::Value,
    key: &str,
) -> String {
    command(handle, name, input, key)["id"]
        .as_str()
        .expect("an id")
        .to_owned()
}

fn account(handle: &centraid_core::Handle, title: &str) -> String {
    added(
        handle,
        "account.add",
        json!({ "title": title, "type": "cash", "currency": "INR" }),
        title,
    )
}

fn payment(handle: &centraid_core::Handle, account: &str, title: &str) -> String {
    added(
        handle,
        "txn.add",
        json!({ "account_id": account, "posted_on": "2026-11-24", "amount_minor": -8450, "title": title }),
        title,
    )
}

#[test]
fn deleting_an_account_forever_names_it_and_counts_what_goes_with_it() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "money-purge");
    let (wallet, cash, purse) = (
        account(&handle, "Wallet"),
        account(&handle, "Cash"),
        account(&handle, "Purse"),
    );
    for title in ["Tea", "Bread", "Bus"] {
        payment(&handle, &wallet, title);
    }
    let coffee = payment(&handle, &cash, "Coffee");
    command(
        &handle,
        "entity.trash",
        json!({ "ids": [coffee] }),
        "coffee-out",
    );
    for (at, id) in [&wallet, &cash, &purse].into_iter().enumerate() {
        command(
            &handle,
            "entity.trash",
            json!({ "ids": [id] }),
            &format!("out-{at}"),
        );
    }
    let trash = text(&open(&handle, "money/trash", false));
    assert_eq!(trash.matches("Account · Erases").count(), 3, "{trash}");
    for (id, title, lines) in [
        (&wallet, "Wallet", "Its 3 transactions are deleted too. "),
        (&cash, "Cash", "Its 1 transaction is deleted too. "),
        (&purse, "Purse", ""),
        (&coffee, "Coffee", ""),
    ] {
        let asked = text(&open(&handle, &format!("money/trash/purge/{id}"), false));
        assert!(
            asked.contains(&format!("Delete “{title}” forever?")),
            "{asked}"
        );
        assert!(
            asked.contains(&format!("\"{lines}This can’t be undone.\"")),
            "{asked}"
        );
    }
}
