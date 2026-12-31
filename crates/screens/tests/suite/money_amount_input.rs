use centraid_domain::apps::money as reads;
use centraid_domain::read::Args;
use serde_json::json;

use super::room_support::{
    change_flag, change_option, change_text, change_text_seq, command, first, open, phone, reader,
    tap, text,
};

#[test]
fn a_malformed_amount_stays_in_the_new_transaction_form_and_is_not_posted() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "money-invalid-amount");
    let account = command(
        &handle,
        "account.add",
        json!({ "title": "Checking", "type": "checking", "currency": "USD" }),
        "add-account",
    )["id"]
        .as_str()
        .expect("new account id")
        .to_owned();
    let form = open(&handle, "money/new", false);
    let selected = first(change_option(
        &handle,
        form.instance,
        "field/account/choice",
        &account,
    ));
    let typed = first(change_text(
        &handle,
        selected.instance,
        "field/amount",
        "12.3.4",
    ));
    assert!(text(&typed).contains("Check the commas and decimal point"));
    let edit = |seq, value| {
        first(super::room_support::change_text_seq(
            &handle,
            typed.instance,
            "field/amount",
            seq,
            value,
        ))
    };
    let comma = text(&edit(2, "72,5"));
    assert!(
        comma.contains("minor=7250") && !comma.contains("Check the commas"),
        "{comma}"
    );
    assert!(text(&edit(3, "1,250")).contains("minor=125000"));
    let typed = edit(4, "12.3.4");
    assert!(text(&typed).contains("Check the commas"));
    drop(handle);
    let handle = super::room_support::restarted(dir.path(), "money-invalid-restart");
    let typed = open(&handle, "money/new", false);
    assert!(
        text(&typed).contains("Check the commas"),
        "{}",
        text(&typed)
    );

    let _save = tap(&handle, typed.instance, "form/save");
    let rows = reader(&handle)
        .run(
            &reads::TXN_ACTIVITY_FILTERED,
            &Args::new()
                .day("from_day", "0001-01-01")
                .day("to_day", "9999-12-31")
                .text("account_id", "")
                .text("category_id", "")
                .int("pending_only", 0)
                .int("uncategorized_only", 0)
                .int("transfers_only", 0)
                .text("title", ""),
        )
        .expect("daily transaction read")
        .rows;
    assert!(
        rows.is_empty(),
        "an invalid amount must not create a transaction"
    );
}

#[test]
fn the_credit_card_choice_saves_the_vault_account_type() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "money-credit-card");
    let form = open(&handle, "money/account/new", false);
    let named = first(change_text(
        &handle,
        form.instance,
        "field/title",
        "My card",
    ));
    let picked = first(change_option(
        &handle,
        named.instance,
        "field/type/choice",
        "credit_card",
    ));
    let _save = tap(&handle, picked.instance, "form/save");
    let rows = reader(&handle)
        .run(&reads::ACCOUNTS, &Args::new())
        .expect("accounts")
        .rows;
    assert!(
        rows.iter()
            .any(|row| row.title == "My card" && row.account_type == "credit_card")
    );
}

#[test]
fn clearing_a_saved_monthly_target_replaces_the_previous_amount_with_zero() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "money-clear-target");
    let category = command(&handle, "category.add", json!({"title": "Books"}), "books");
    let id = category["id"].as_str().unwrap();
    for (month, text) in [("2026-04", ""), ("2026-05", "-")] {
        command(
            &handle,
            "budget.set",
            json!({"month": month, "category_id": id, "amount": "123.45"}),
            month,
        );
        let target = open(&handle, &format!("money/budget/{id}/{month}/USD"), false);
        let cleared = first(change_text(&handle, target.instance, "field/amount", text));
        let _save = tap(&handle, cleared.instance, "form/save");
        let rows = reader(&handle)
            .run(&reads::BUDGETS_FOR_MONTH, &Args::new().text("month", month))
            .expect("monthly targets")
            .rows;
        let saved = rows.iter().find(|row| row.category_id == id).unwrap();
        assert_eq!(saved.amount_minor, 0, "cleared with {text:?}");
    }
}

fn pick_category(handle: &centraid_core::Handle, form: u64, row: &str, category: &str) {
    let list = first(tap(handle, form, row));
    tap(handle, list.instance, &format!("pick/{category}"));
}

#[test]
fn malformed_edits_block_save_until_that_field_is_corrected() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "money-invalid-fields");
    let account = command(
        &handle,
        "account.add",
        json!({"title": "Cash", "type": "checking", "currency": "USD"}),
        "cash",
    );
    let account = account["id"].as_str().unwrap();
    let category = command(&handle, "category.add", json!({"title": "Books"}), "books");
    let category = category["id"].as_str().unwrap();
    for (route, field) in [
        (format!("money/budget/{category}/2026-01/USD"), "amount"),
        (format!("money/account/{account}/checkpoint"), "balance"),
        ("money/budget/new".to_owned(), "amount"),
        ("money/new".to_owned(), "split_amt_0"),
    ] {
        let id = open(&handle, &route, false).instance;
        if route == "money/budget/new" {
            pick_category(&handle, id, "field/category", category);
        }
        if route == "money/new" {
            change_option(&handle, id, "field/account/choice", account);
            change_flag(&handle, id, "field/more", true);
            tap(&handle, id, "repeat/splits/add");
            pick_category(&handle, id, "field/split_cat_0", category);
            change_text(&handle, id, "field/amount", "10");
        }
        let selector = format!("field/{field}");
        let edit = |seq, value| {
            text(&first(super::room_support::change_text_seq(
                &handle, id, &selector, seq, value,
            )))
        };
        let valid = edit(1, "10");
        assert!(!valid.contains("save_disabled"), "{route}: {valid}");
        for (seq, malformed) in [(2, "1x2"), (3, "−5"), (4, "1,234,56")] {
            let invalid = edit(seq, malformed);
            assert!(
                invalid.contains("Check the commas and decimal point")
                    && invalid.contains("save_disabled"),
                "{route}: {invalid}"
            );
        }
        if route == "money/new" {
            let other = first(super::room_support::change_text_seq(
                &handle,
                id,
                "field/amount",
                2,
                "25",
            ));
            assert!(text(&other).contains("save_disabled"));
        }
        let corrected = edit(5, "25");
        assert!(
            !corrected.contains("Check the commas and decimal point")
                && !corrected.contains("save_disabled"),
            "{route}: {corrected}"
        );
    }
}

#[test]
fn removing_a_split_preserves_the_surviving_fields_and_never_reuses_a_selector() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "money-split-selectors");
    command(
        &handle,
        "account.add",
        json!({"title": "Cash", "type": "checking", "currency": "USD"}),
        "cash",
    );
    let id = open(&handle, "money/new", false).instance;
    change_flag(&handle, id, "field/more", true);
    tap(&handle, id, "repeat/splits/add");
    tap(&handle, id, "repeat/splits/add");
    change_text(&handle, id, "field/split_amt_1", "1x2");
    let after = text(&first(tap(&handle, id, "split/0/remove")));
    assert!(after.contains("split/1/remove") && after.contains("split_cat_1"));
    assert!(after.contains("split_amt_1") && after.contains("Check the commas and decimal point"));
    let added = text(&first(tap(&handle, id, "repeat/splits/add")));
    assert!(!added.contains("split/0/remove"));
    assert!(added.contains("split/2/remove") && added.contains("split_amt_2"));
    let fixed = first(super::room_support::change_text_seq(
        &handle,
        id,
        "field/split_amt_1",
        2,
        "12",
    ));
    assert!(!text(&fixed).contains("Check the commas and decimal point"));
}

#[test]
fn one_category_follows_a_changed_amount_and_parts_that_do_not_add_up_keep_save_off() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "money-split-follows");
    let id_of = |name: &str, input, key: &str| {
        command(&handle, name, input, key)["id"]
            .as_str()
            .expect("an id")
            .to_owned()
    };
    let account = id_of(
        "account.add",
        json!({"title": "Cash", "type": "checking", "currency": "USD"}),
        "cash",
    );
    let books = id_of("category.add", json!({"title": "Books"}), "books");
    let music = id_of("category.add", json!({"title": "Music"}), "music");
    let parts = |txn: &str| {
        reader(&handle)
            .run(&reads::TXN_SPLITS, &Args::new().text("txn", txn))
            .expect("splits")
            .rows
            .into_iter()
            .map(|row| (row.category_id, row.amount_minor))
            .collect::<Vec<_>>()
    };
    for (case, amount, direction, category, expected) in [
        ("raise", "20", None, None, (&books, -2000)),
        ("lower", "5", None, None, (&books, -500)),
        ("income", "12", Some("income"), None, (&books, 1200)),
        ("category", "7", None, Some(&music), (&music, -700)),
    ] {
        let txn = id_of(
            "transaction.add",
            json!({"account_id": account, "posted_on": "2026-11-24", "amount": "10.00", "flow": "out", "category_id": books}),
            case,
        );
        let form = open(&handle, &format!("money/txn/{txn}/edit"), false).instance;
        change_text(&handle, form, "field/amount", amount);
        if let Some(direction) = direction {
            change_option(&handle, form, "field/direction/choice", direction);
        }
        if let Some(category) = category {
            pick_category(&handle, form, "field/category", category);
        }
        tap(&handle, form, "form/save");
        assert_eq!(parts(&txn), [(expected.0.clone(), expected.1)], "{case}");
    }

    let txn = id_of(
        "transaction.add",
        json!({"account_id": account, "posted_on": "2026-11-24", "amount": "10.00", "flow": "out", "splits": [
            {"category_id": books, "amount": "6.00", "flow": "out"},
            {"category_id": music, "amount": "4.00", "flow": "out"},
        ]}),
        "two",
    );
    let form = open(&handle, &format!("money/txn/{txn}/edit"), false).instance;
    let changed = text(&first(change_text(&handle, form, "field/amount", "20")));
    assert!(
        changed.contains("Left to split: $10.00") && changed.contains("save_disabled"),
        "{changed}"
    );
    tap(&handle, form, "form/save");
    assert_eq!(parts(&txn), [(books.clone(), -600), (music.clone(), -400)]);
    let over = text(&first(change_text_seq(
        &handle,
        form,
        "field/amount",
        2,
        "8",
    )));
    assert!(
        over.contains("$2.00 too much") && over.contains("save_disabled"),
        "{over}"
    );
    let even = text(&first(change_text_seq(
        &handle,
        form,
        "field/split_amt_1",
        3,
        "2",
    )));
    assert!(
        even.contains("Left to split: $0.00") && !even.contains("save_disabled"),
        "{even}"
    );
    tap(&handle, form, "form/save");
    assert_eq!(parts(&txn), [(books, -600), (music, -200)]);
}

#[test]
fn a_part_without_a_category_is_never_dropped_on_save() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "money-part-without-category");
    command(
        &handle,
        "account.add",
        json!({"title": "Cash", "type": "checking", "currency": "USD"}),
        "cash",
    );
    let id = open(&handle, "money/new", false).instance;
    change_text(&handle, id, "field/amount", "500");
    change_flag(&handle, id, "field/more", true);
    let whole = text(&first(tap(&handle, id, "repeat/splits/add")));
    assert!(
        whole.contains("Each part needs a category and an amount")
            && whole.contains("save_disabled"),
        "{whole}"
    );
    let over = text(&first(change_text(&handle, id, "field/split_amt_0", "800")));
    assert!(
        over.contains("$300.00 too much") && over.contains("save_disabled"),
        "{over}"
    );
    let collapsed = text(&first(change_flag(&handle, id, "field/more", false)));
    assert!(collapsed.contains("$300.00 too much"), "{collapsed}");
    tap(&handle, id, "form/save");
    let saved = reader(&handle)
        .run(&reads::TXN_ACTIVITY, &Args::new())
        .expect("the ledger")
        .rows;
    assert!(saved.is_empty(), "nothing was saved");
}

#[test]
fn the_first_account_returns_to_the_account_field_and_leaves_the_category_alone() {
    for categorized in [false, true] {
        let dir = tempfile::tempdir().expect("temporary directory");
        let handle = phone(dir.path(), "money-first-account");
        let form = open(&handle, "money/new", false);
        if categorized {
            let categories = first(tap(&handle, form.instance, "field/category"));
            let _picked = tap(&handle, categories.instance, "pick/category:food.dining");
        }
        let account = first(tap(&handle, form.instance, "field/add_account"));
        let _named = change_text(&handle, account.instance, "field/title", "Sunrise");
        let returned = first(tap(&handle, account.instance, "form/save"));
        assert!(text(&returned).contains("Sunrise"), "{}", text(&returned));
        let _amount = change_text(&handle, returned.instance, "field/amount", "45");
        let _payee = change_text(&handle, returned.instance, "field/title", "Sunflower");
        let _save = tap(&handle, returned.instance, "form/save");
        let rows = reader(&handle)
            .run(
                &reads::TXN_ACTIVITY_FILTERED,
                &Args::new()
                    .day("from_day", "0001-01-01")
                    .day("to_day", "9999-12-31")
                    .text("account_id", "")
                    .text("category_id", "")
                    .int("pending_only", 0)
                    .int("uncategorized_only", 0)
                    .int("transfers_only", 0)
                    .text("title", ""),
            )
            .expect("saved transactions")
            .rows;
        assert_eq!(rows.len(), 1, "new account, categorized={categorized}");
        assert_eq!(rows[0].title, "Sunflower");
        assert_eq!(rows[0].account_title, "Sunrise");
        assert_eq!(rows[0].amount_minor, -4500);
        assert_eq!(
            rows[0].category_id.as_deref(),
            categorized.then_some("category:food.dining")
        );
    }
}

#[test]
fn new_transaction_direction_round_trip_leaves_no_discard_prompt_or_draft() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "money-direction");
    open(&handle, "money", true);
    let form = open(&handle, "money/new", false).instance;
    let direction = "field/direction/choice";
    assert!(text(&first(change_option(&handle, form, direction, "income"))).contains("dirty"));
    change_option(&handle, form, direction, "expense");
    let picker = first(tap(&handle, form, "field/category"));
    let returned =
        super::room_support::shown_at(&tap(&handle, picker.instance, "back"), "money/new");
    assert!(!text(&returned).contains("dirty"), "{}", text(&returned));
    super::room_support::shown_at(&tap(&handle, form, "form/cancel"), "money");
    drop(handle);
    let handle = super::room_support::restarted(dir.path(), "money-direction-restart");
    let reopened = open(&handle, "money/new", false);
    assert!(!text(&reopened).contains("dirty"));
}

#[test]
fn new_transaction_direction_round_trip_protects_an_unresolved_amount() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "money-direction-invalid");
    let form = open(&handle, "money/new", false).instance;
    let direction = "field/direction/choice";
    change_option(&handle, form, direction, "income");
    change_text(&handle, form, "field/amount", "12.3.4");
    change_option(&handle, form, direction, "expense");
    let cancel = tap(&handle, form, "form/cancel");
    assert!(
        cancel
            .shown
            .iter()
            .any(|s| text(s).contains("Discard changes?"))
    );
    drop(handle);
    let handle = super::room_support::restarted(dir.path(), "money-invalid-restart");
    let reopened = open(&handle, "money/new", false);
    assert!(text(&reopened).contains("Check the commas and decimal point"));
}
