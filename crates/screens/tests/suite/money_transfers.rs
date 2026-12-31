use centraid_domain::apps::money::{TXN_ACTIVITY, TXN_TRANSFER, TxnSummary};
use centraid_domain::read::Args;
use serde_json::json;

use super::room_support::{
    change_option, change_text, command, first, open, phone, reader, shown_at, status_of, tap, text,
};

fn account(handle: &centraid_core::Handle, title: &str, currency: &str, minor: i64) -> String {
    let kind = if minor < 0 { "credit_card" } else { "savings" };
    command(
        handle,
        "account.add",
        json!({
            "title": title, "type": kind, "currency": currency, "opening_on": "2026-11-01",
            "opening": centraid_vault::commands::money::decimal(minor.abs(), "USD"), "opening_owed": minor < 0,
        }),
        title,
    )["id"]
        .as_str()
        .expect("an id")
        .to_owned()
}

fn lines(handle: &centraid_core::Handle) -> Vec<TxnSummary> {
    reader(handle)
        .run(&TXN_ACTIVITY, &Args::new())
        .expect("the transactions")
        .rows
}

#[test]
fn a_transfer_says_both_balances_writes_both_sides_and_is_one_undo() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "money-transfer");
    let savings = account(&handle, "Savings", "INR", 31_248_000);
    let card = account(&handle, "Card", "INR", -1_824_000);
    let list = open(&handle, "money", true);
    let form = first(tap(&handle, list.instance, "key/add"));
    change_option(&handle, form.instance, "field/direction", "transfer");
    change_option(&handle, form.instance, "field/from", &savings);
    let asked = first(change_text(&handle, form.instance, "field/amount", "15000"));
    let shown = text(&asked);
    for held in [
        "₹3,12,480, then ₹2,97,480",
        "-₹18,240, then -₹3,240",
        "Written to both accounts at once.",
    ] {
        assert!(shown.contains(held), "no {held}: {shown}");
    }

    let swapped = text(&first(tap(&handle, form.instance, "field/swap")));
    assert!(
        swapped.contains("-₹18,240, then -₹33,240")
            && swapped.contains("₹3,12,480, then ₹3,27,480"),
        "{swapped}"
    );
    tap(&handle, form.instance, "field/swap");
    let saved = shown_at(&tap(&handle, form.instance, "form/save"), "money");
    let made = lines(&handle);
    assert_eq!(made.len(), 2);
    assert!(made.iter().all(|line| line.transfer), "{made:?}");
    let of = |id: &str| {
        made.iter()
            .find(|line| line.account_id == id)
            .map(|line| line.amount_minor)
    };
    assert_eq!(
        (of(&savings), of(&card)),
        (Some(-1_500_000), Some(1_500_000))
    );
    let pair = reader(&handle)
        .run(&TXN_TRANSFER, &Args::new().text("txn", &made[0].id))
        .expect("the pair")
        .rows;
    assert_eq!(pair.len(), 1);
    assert!(!text(&saved).contains("No payee"), "{}", text(&saved));
    let undo = status_of(&saved)
        .expect("the transfer is said")
        .action_selector_id
        .clone();
    tap(&handle, saved.instance, &undo);
    assert!(lines(&handle).is_empty());
}

#[test]
fn two_currencies_ask_for_both_amounts_and_a_swap_exchanges_them() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "money-transfer-two");
    let rupees = account(&handle, "Savings", "INR", 1_000_000);
    let dollars = account(&handle, "Travel", "USD", 50_000);
    let form = open(&handle, "money/new", false);
    change_option(&handle, form.instance, "field/direction", "transfer");
    change_option(&handle, form.instance, "field/from", &rupees);
    let one = text(&first(change_text(
        &handle,
        form.instance,
        "field/amount",
        "850",
    )));
    assert!(
        one.contains("Amount that arrives") && one.contains("save_disabled"),
        "{one}"
    );
    let both = text(&first(change_text(
        &handle,
        form.instance,
        "field/arrives",
        "10",
    )));
    assert!(
        both.contains("₹10,000, then ₹9,150") && both.contains("$500.00, then $510.00"),
        "{both}"
    );
    let swapped = text(&first(tap(&handle, form.instance, "field/swap")));
    assert!(
        swapped.contains("$500.00, then $490.00") && swapped.contains("₹10,000, then ₹10,850"),
        "{swapped}"
    );
    tap(&handle, form.instance, "form/save");
    let made = lines(&handle);
    let of = |id: &str| {
        made.iter()
            .find(|line| line.account_id == id)
            .map(|line| line.amount_minor)
    };
    assert_eq!((of(&dollars), of(&rupees)), (Some(-1_000), Some(85_000)));
}

#[test]
fn a_transfer_never_names_one_account_twice() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "money-transfer-same");
    let first_one = account(&handle, "Savings", "INR", 1_000);
    let form = open(&handle, "money/new", false);
    let alone = text(&first(change_option(
        &handle,
        form.instance,
        "field/direction",
        "transfer",
    )));
    assert!(alone.contains("A transfer needs two accounts."), "{alone}");
    let second = account(&handle, "Current", "INR", 2_000);
    change_option(&handle, form.instance, "field/from", &first_one);
    change_text(&handle, form.instance, "field/amount", "5");
    let turned = text(&first(change_option(
        &handle,
        form.instance,
        "field/from",
        &second,
    )));
    assert!(!turned.contains("save_disabled"), "{turned}");
    tap(&handle, form.instance, "form/save");
    let made = lines(&handle);
    assert_eq!(made.len(), 2);
    assert_ne!(made[0].account_id, made[1].account_id);
    assert!(
        made.iter()
            .any(|line| line.account_id == second && line.amount_minor == -500),
        "{made:?}"
    );
}
