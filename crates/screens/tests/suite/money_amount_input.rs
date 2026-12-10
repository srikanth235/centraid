use centraid_domain::apps::money as reads;
use centraid_domain::read::Args;
use serde_json::json;

use super::room_support::{
    change_option, change_text, command, first, open, phone, reader, tap, text,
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

    let _save = tap(&handle, typed.instance, "save");
    let rows = reader(&handle)
        .run(
            &reads::TXN_ACTIVITY_FILTERED,
            &Args::new()
                .day("from_day", "0001-01-01")
                .day("to_day", "9999-12-31")
                .text("account_id", "")
                .text("category_id", "")
                .int("pending_only", 0)
                .int("uncategorized_only", 0),
        )
        .expect("daily transaction read")
        .rows;
    assert!(
        rows.is_empty(),
        "an invalid amount must not create a transaction"
    );
}
