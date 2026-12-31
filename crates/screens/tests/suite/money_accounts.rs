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
        "transaction.add",
        json!({ "account_id": account, "posted_on": "2026-11-24", "amount": "84.50", "flow": "out", "title": title }),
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
    assert_eq!(trash.matches("detail=\"Account").count(), 3, "{trash}");
    assert!(
        trash.contains("detail=\"Account, 3 transactions\" meta=\"Erases "),
        "{trash}"
    );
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
        json!({ "title": "Wallet", "type": "cash", "currency": "USD", "opening": "5.00", "opening_on": "2026-11-01" }),
        "wallet",
    );
    added(
        &handle,
        "transaction.add",
        json!({ "account_id": wallet, "posted_on": "2026-11-24", "amount": "12.00", "flow": "out", "title": "Tea" }),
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
    assert!(
        at("\"Afghan afghani\"") < at("\"United Arab Emirates dirham\""),
        "{shown}"
    );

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
fn the_first_account_preserves_the_amount_entered_in_the_phones_currency() {
    for (entered, exact) in [("45", true), ("45.50", false)] {
        let dir = tempfile::tempdir().expect("temporary directory");
        let handle = phone(dir.path(), "money-first-change");
        let new = opened_in(&handle, "money/new", "USD");
        assert!(text(&new).contains("Check the currency (USD)"));
        change_text(&handle, new.instance, "field/amount", entered);
        let account = first(tap(&handle, new.instance, "field/add_account"));
        change_text(&handle, account.instance, "field/title", "Cash");
        change_option(&handle, account.instance, "field/type", "cash");
        let list = first(tap(&handle, account.instance, "field/currency"));
        let account = shown_at(
            &tap(&handle, list.instance, "currency/JPY"),
            "money/account/new",
        );
        let returned = shown_at(&tap(&handle, account.instance, "form/save"), "money/new");
        let shown = text(&returned);
        if exact {
            assert!(
                shown.contains("minor=45 ") && !shown.contains("save_disabled"),
                "{shown}"
            );
        } else {
            assert!(
                shown.contains("save_disabled") && shown.contains("45.50"),
                "{shown}"
            );
        }
        tap(&handle, returned.instance, "form/save");
        let saved = reader(&handle)
            .run(
                &centraid_domain::apps::money::TXN_ACTIVITY,
                &centraid_domain::read::Args::new(),
            )
            .expect("ledger")
            .rows;
        if exact {
            assert_eq!(saved.len(), 1);
            assert_eq!(saved[0].amount_minor, -45);
        } else {
            assert!(saved.is_empty());
        }
    }
}

#[test]
fn inexact_and_oversized_amounts_survive_restart_and_switching_back_to_their_account() {
    for (from, to, typed, expected) in [
        ("INR", "JPY", "45.50", "minor=4550 "),
        (
            "JPY",
            "INR",
            "9223372036854775807",
            "minor=9223372036854775807 ",
        ),
    ] {
        let dir = tempfile::tempdir().expect("temporary directory");
        let handle = phone(dir.path(), "money-change-draft");
        let create = |currency: &str| {
            added(
                &handle,
                "account.add",
                json!({ "title": currency, "type": "cash", "currency": currency }),
                currency,
            )
        };
        let (original, other) = (create(from), create(to));
        let form = open(&handle, "money/new", false).instance;
        change_option(&handle, form, "field/account/choice", &original);
        change_text(&handle, form, "field/amount", typed);
        change_option(&handle, form, "field/account/choice", &other);
        change_text(&handle, form, "field/title", "Bus");
        drop(handle);
        let handle = super::room_support::restarted(dir.path(), "money-change-restart");
        let restored = open(&handle, "money/new", false);
        let shown = text(&restored);
        assert!(
            shown.contains("save_disabled") && shown.contains(typed) && shown.contains("Bus"),
            "{shown}"
        );
        let fixed = text(&first(change_option(
            &handle,
            restored.instance,
            "field/account/choice",
            &original,
        )));
        assert!(
            fixed.contains(expected) && !fixed.contains("save_disabled"),
            "{fixed}"
        );
    }
}

#[test]
fn moving_a_transaction_between_currencies_keeps_the_entered_amount_and_its_parts() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "money-change-splits");
    let cash = account(&handle, "Cash");
    let yen = added(
        &handle,
        "account.add",
        json!({ "title": "Yen", "type": "cash", "currency": "JPY" }),
        "yen",
    );
    let bus = added(&handle, "category.add", json!({ "title": "Bus" }), "bus");
    let tea = added(&handle, "category.add", json!({ "title": "Tea" }), "tea");
    let txn = added(
        &handle,
        "transaction.add",
        json!({"account_id": cash, "posted_on": "2026-11-24", "amount": "11.00", "flow": "out", "splits": [
            {"category_id": bus, "amount": "6.00", "flow": "out"},
            {"category_id": tea, "amount": "5.00", "flow": "out"},
        ]}),
        "trip",
    );
    for (id, parts) in [(&yen, [-6, -5]), (&cash, [-600, -500])] {
        let form = open(&handle, &format!("money/txn/{txn}/edit"), false).instance;
        change_option(&handle, form, "field/account/choice", id);
        tap(&handle, form, "form/save");
        let mut amounts = reader(&handle)
            .run(
                &centraid_domain::apps::money::TXN_SPLITS,
                &centraid_domain::read::Args::new().text("txn", &txn),
            )
            .expect("splits")
            .rows
            .into_iter()
            .map(|row| row.amount_minor)
            .collect::<Vec<_>>();
        amounts.sort_unstable();
        assert_eq!(amounts, parts);
    }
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
                "transaction.add",
                json!({
                    "account_id": id, "posted_on": format!("2026-11-2{day}"), "amount": "188.00", "flow": "out",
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
            json!({ "category_id": groceries, "month": "2026-11", "currency": currency, "amount": centraid_vault::commands::money::decimal(amount, currency)}),
            &format!("budget-{currency}"),
        );
    }

    let money = text(&open(&handle, "money", true));
    let first = money.find("₹564").unwrap_or_else(|| panic!("{money}"));
    let second = money
        .find("\"Spent in EUR\"")
        .unwrap_or_else(|| panic!("{money}"));
    assert!(first < second, "{money}");
    assert!(money.contains("Budgets €200.00 · Left €12.00"), "{money}");
    assert!(money.contains("-₹188 · -€188.00"), "{money}");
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
        &format!("money/budget/{groceries}/2026-11/EUR"),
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

#[test]
fn two_sides_of_a_transfer_are_linked_by_hand_and_leave_spending() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "money-transfer");
    let (wallet, savings) = (account(&handle, "Wallet"), account(&handle, "Savings"));
    let line = |account: &str, day: &str, amount: i64, title: &str| {
        added(
            &handle,
            "transaction.add",
            json!({ "account_id": account, "posted_on": day, "amount": centraid_vault::commands::money::magnitude(amount, "USD"), "flow": centraid_vault::commands::money::flow(amount), "title": title }),
            title,
        )
    };
    let out = line(&wallet, "2026-11-20", -50_000, "To savings");
    let far = line(&savings, "2026-11-02", 50_000, "Older deposit");
    let near = line(&savings, "2026-11-21", 50_000, "Deposit");
    let same_account = line(&wallet, "2026-11-20", 50_000, "Refund");
    let other_amount = line(&savings, "2026-11-20", 49_000, "Interest");

    let page = format!("money/txn/{out}");
    let detail = open(&handle, &page, false);
    let picker = first(tap(&handle, detail.instance, "menu/transfer"));
    let shown = text(&picker);
    assert!(shown.contains("Link to which transaction?"), "{shown}");
    let at = |id: &str| shown.find(&format!("#side/{id}"));
    assert!(at(&near).expect("the nearest") < at(&far).expect("the other"));
    assert_eq!((at(&same_account), at(&other_amount)), (None, None));
    assert!(shown.contains("Savings · Sat 21 Nov"), "{shown}");

    let linked = shown_at(
        &tap(&handle, picker.instance, &format!("side/{near}")),
        &page,
    );
    assert!(
        text(&linked).contains("Savings · Sat 21 Nov"),
        "{}",
        text(&linked)
    );
    let spent = || {
        reader(&handle)
            .run(
                &centraid_domain::apps::money::CASHFLOW_WINDOW,
                &centraid_domain::read::Args::new()
                    .text("from_day", "2026-11-01")
                    .text("to_day", "2026-11-30"),
            )
            .expect("the month")
            .rows[0]
            .outflow_minor
    };
    assert_eq!(spent(), 0);
    let undo = status_of(&linked)
        .expect("the link is said")
        .action_selector_id
        .clone();
    tap(&handle, linked.instance, &undo);
    assert_eq!(spent(), 50_000);

    command(
        &handle,
        "transaction.link_transfer",
        json!({ "id": out, "other_id": near }),
        "again",
    );
    let other = text(&open(&handle, &format!("money/txn/{near}"), false));
    assert!(other.contains("Wallet · Fri 20 Nov"), "{other}");

    let none = open(
        &handle,
        &format!("money/txn/{other_amount}/transfer"),
        false,
    );
    assert!(
        text(&none).contains("No matching transaction in another account."),
        "{}",
        text(&none)
    );
}

#[test]
fn an_account_without_a_number_is_renamed() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "money-rename-account");
    let wallet = account(&handle, "Wallet");
    let page = format!("money/account/{wallet}");
    let detail = open(&handle, &page, false);
    let form = first(tap(&handle, detail.instance, "menu/edit"));
    change_text(&handle, form.instance, "field/title", "Wallet two");
    let answer = tap(&handle, form.instance, "form/save");
    let saved = shown_at(&answer, &page);
    assert!(text(&saved).contains("Wallet two"), "{}", text(&saved));
}
