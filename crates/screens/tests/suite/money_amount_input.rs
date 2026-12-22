use centraid_domain::apps::money as reads;
use centraid_domain::read::Args;
use serde_json::json;

use super::room_support::{
    change_flag, change_option, change_text, command, first, open, phone, reader, tap, text,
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
    assert!(text(&typed).contains("correctly grouped digits"));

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
                .int("transfers_only", 0),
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
            json!({"month": month, "category_id": id, "amount_minor": 12345}),
            month,
        );
        let target = open(&handle, &format!("money/target/{id}/{month}"), false);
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
        (format!("money/target/{category}/2026-01"), "amount"),
        (format!("money/account/{account}/checkpoint"), "balance"),
        ("money/budgets".to_owned(), "amount"),
        ("money/new".to_owned(), "split_amt_0"),
    ] {
        let id = open(&handle, &route, false).instance;
        if route == "money/budgets" {
            change_option(&handle, id, "field/category/choice", category);
        }
        if route == "money/new" {
            change_option(&handle, id, "field/account/choice", account);
            change_flag(&handle, id, "field/more", true);
            tap(&handle, id, "repeat/splits/add");
            change_text(&handle, id, "field/amount", "20");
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
                invalid.contains("correctly grouped digits") && invalid.contains("save_disabled"),
                "{route}: {invalid}"
            );
        }
        if route == "money/new" {
            let other = first(super::room_support::change_text_seq(
                &handle,
                id,
                "field/amount",
                2,
                "30",
            ));
            assert!(text(&other).contains("save_disabled"));
        }
        let corrected = edit(5, "25");
        assert!(
            !corrected.contains("correctly grouped digits") && !corrected.contains("save_disabled"),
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
    assert!(after.contains("split_amt_1") && after.contains("correctly grouped digits"));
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
    assert!(!text(&fixed).contains("correctly grouped digits"));
}
