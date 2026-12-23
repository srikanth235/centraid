use serde_json::json;

use centraid_api_proto::core_v1 as wire;

use super::room_support::{
    change_text, command, first, open, phone, room_call, shown_at, status_of, tap, text,
};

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

fn opened_in(handle: &centraid_core::Handle, key: &str, currency: &str) -> wire::RoomShown {
    first(room_call(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: key.to_owned(),
            tab: "home".to_owned(),
            currency: currency.to_owned(),
            ..Default::default()
        }),
    ))
}

#[test]
fn a_currency_is_chosen_from_a_list_and_a_change_can_be_undone() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "money-currency");
    let wallet = added(
        &handle,
        "account.add",
        json!({ "title": "Wallet", "type": "cash", "currency": "USD", "opening_minor": 500, "opening_on": "2026-11-01" }),
        "wallet",
    );
    added(
        &handle,
        "txn.add",
        json!({ "account_id": wallet, "posted_on": "2026-11-24", "amount_minor": -1200, "title": "Tea" }),
        "tea",
    );
    let page = format!("money/account/{wallet}");
    opened_in(&handle, &page, "EUR");
    let list = opened_in(&handle, &format!("{page}/currency"), "EUR");
    let shown = text(&list);
    let at = |row: &str| {
        shown
            .find(row)
            .unwrap_or_else(|| panic!("no {row}: {shown}"))
    };
    assert!(at("\"US dollar\"") < at("\"Euro\""), "{shown}");
    assert!(at("\"Euro\"") < at("All currencies"), "{shown}");
    assert!(at("All currencies") < at("\"Japanese yen\""), "{shown}");

    let found = text(&first(change_text(
        &handle,
        list.instance,
        "field/search",
        "yen",
    )));
    assert!(found.contains("Japanese yen"), "{found}");
    assert!(!found.contains("Euro"), "{found}");
    let asked = text(&first(tap(&handle, list.instance, "currency/JPY")));
    assert!(!asked.contains("rescales"), "{asked}");
    let changed = shown_at(&tap(&handle, list.instance, "confirm/yes"), &page);
    let line = status_of(&changed).expect("the change is said");
    assert_eq!(line.sentence, "Currency changed");
    assert!(text(&changed).contains("-¥7"), "{}", text(&changed));
    let undo = line.action_selector_id.clone();
    let undone = shown_at(&tap(&handle, changed.instance, &undo), &page);
    assert!(text(&undone).contains("-$7.00"), "{}", text(&undone));
}

#[test]
fn a_new_account_takes_the_phones_currency_until_another_is_chosen() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "money-new-currency");
    let form = opened_in(&handle, "money/account/new", "INR");
    assert!(
        text(&form).contains("INR · Indian rupee"),
        "{}",
        text(&form)
    );
    change_text(&handle, form.instance, "field/title", "Wallet");
    let list = first(tap(&handle, form.instance, "field/currency"));
    let back = shown_at(
        &tap(&handle, list.instance, "currency/EUR"),
        "money/account/new",
    );
    let shown = text(&back);
    assert!(shown.contains("EUR · Euro"), "{shown}");
    assert!(shown.contains("Wallet"), "{shown}");
}
