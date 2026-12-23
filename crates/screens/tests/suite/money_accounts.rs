use serde_json::json;

use centraid_api_proto::core_v1 as wire;

use super::room_support::{
    change_option, change_text, command, first, open, phone, reader, room_call, shown_at,
    status_of, tap, text,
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

#[test]
fn an_account_is_renamed_and_corrected_in_the_form_it_was_made_in() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "money-edit-account");
    let wallet = added(
        &handle,
        "account.add",
        json!({ "title": "Walet", "type": "cash", "currency": "INR", "external_ref": "1234" }),
        "wallet",
    );
    let page = format!("money/account/{wallet}");
    let detail = open(&handle, &page, false);
    let form = first(tap(&handle, detail.instance, "menu/edit"));
    let shown = text(&form);
    for held in ["Edit account", "Walet", "1234", "INR · Indian rupee"] {
        assert!(shown.contains(held), "{shown}");
    }
    let list = first(tap(&handle, form.instance, "field/currency"));
    let list_key = &list.room.as_ref().expect("a room").key;
    assert_eq!(list_key, &format!("{page}/currency"));
    tap(&handle, list.instance, "currency/INR");

    change_text(&handle, form.instance, "field/title", "Wallet");
    change_text(&handle, form.instance, "field/number", "5678");
    change_option(&handle, form.instance, "field/type", "savings");
    let saved = shown_at(&tap(&handle, form.instance, "form/save"), &page);
    let now = text(&saved);
    assert!(now.contains("Wallet") && now.contains("Savings"), "{now}");
    let numbers = || {
        reader(&handle)
            .run(
                &centraid_domain::apps::money::ACCOUNT_IMPORT_REFS,
                &centraid_domain::read::Args::new(),
            )
            .expect("the accounts")
            .rows
            .into_iter()
            .filter_map(|account| account.external_ref)
            .collect::<Vec<_>>()
    };
    assert_eq!(numbers(), ["5678"]);
    let undo = status_of(&saved)
        .expect("the edit is said")
        .action_selector_id
        .clone();
    let undone = text(&shown_at(&tap(&handle, saved.instance, &undo), &page));
    assert!(
        undone.contains("Walet") && undone.contains("Cash"),
        "{undone}"
    );
    assert_eq!(numbers(), ["1234"]);
}

#[test]
fn every_currency_has_its_own_line_and_the_one_used_most_is_first() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "money-two-currencies");
    let groceries = added(&handle, "category.add", json!({ "title": "Trip" }), "trip");
    for (title, currency, days) in [("Travel", "EUR", 1), ("Wallet", "INR", 3)] {
        let id = added(
            &handle,
            "account.add",
            json!({ "title": title, "type": "cash", "currency": currency }),
            title,
        );
        for day in 0..days {
            added(
                &handle,
                "txn.add",
                json!({
                    "account_id": id, "posted_on": format!("2026-11-2{day}"), "amount_minor": -18_800,
                    "title": "Food", "category_id": groceries,
                }),
                &format!("{title}-{day}"),
            );
        }
    }
    for (currency, amount) in [("EUR", 20_000), ("INR", 50_000)] {
        command(
            &handle,
            "budget.set",
            json!({ "category_id": groceries, "month": "2026-11", "currency": currency, "amount_minor": amount }),
            &format!("budget-{currency}"),
        );
    }

    let money = text(&open(&handle, "money", true));
    let first = money.find("₹564").unwrap_or_else(|| panic!("{money}"));
    let second = money
        .find("\"Spent in EUR\"")
        .unwrap_or_else(|| panic!("{money}"));
    assert!(first < second, "{money}");
    assert!(money.contains("Planned €200.00 · Left €12.00"), "{money}");
    assert!(!money.contains('$'), "{money}");

    let home = text(&open(&handle, "home", true));
    assert!(
        home.contains("\"₹564\" caption=\"and €188.00 spent\""),
        "{home}"
    );

    let budgets = text(&open(&handle, "money/budgets", false));
    assert!(budgets.contains("€188.00"), "{budgets}");
    assert!(budgets.contains("of €200.00"), "{budgets}");
    assert!(budgets.contains("of ₹500"), "{budgets}");
    let target = text(&open(
        &handle,
        &format!("money/target/{groceries}/2026-11/EUR"),
        false,
    ));
    assert!(
        target.contains("€200.00") && !target.contains('₹'),
        "{target}"
    );

    let spending = text(&open(&handle, "money/spending", true));
    let at = |code: &str| {
        spending
            .find(&format!("#section/currency/{code}"))
            .unwrap_or_else(|| panic!("{spending}"))
    };
    assert!(at("INR") < at("EUR"), "{spending}");
    assert!(!spending.contains("section/currency/USD"), "{spending}");
}
