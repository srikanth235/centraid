use centraid_domain::apps::money::{ACCOUNT_BY_ID, ACCOUNTS};
use centraid_domain::read::Args;
use serde_json::json;

use super::room_support::{
    change_moment, change_option, change_text, command, first, open, phone, reader, shown_at,
    status_of, tap, text,
};

fn opening(handle: &centraid_core::Handle, title: &str) -> (i64, Option<String>) {
    let account = reader(handle)
        .run(&ACCOUNTS, &Args::new())
        .expect("the accounts")
        .rows
        .into_iter()
        .find(|account| account.title == title)
        .unwrap_or_else(|| panic!("no {title}"));
    (account.opening_minor, account.opening_on)
}

#[test]
fn a_new_account_starts_from_what_is_in_it_and_an_empty_box_is_not_a_zero() {
    for (title, kind, typed, held) in [
        ("Savings", "savings", "48250", Some(4_825_000)),
        ("Card", "credit_card", "18240", Some(-1_824_000)),
        ("Car", "loan", "840000", Some(-84_000_000)),
        ("Wallet", "cash", "0", Some(0)),
        ("Purse", "cash", "", None),
    ] {
        let dir = tempfile::tempdir().expect("temporary directory");
        let handle = phone(dir.path(), "money-opening-new");
        let form = open(&handle, "money/account/new", false);
        change_text(&handle, form.instance, "field/title", title);
        change_option(&handle, form.instance, "field/type", kind);
        let asked = first(change_text(&handle, form.instance, "field/opening", typed));
        let label = if matches!(kind, "credit_card" | "loan") {
            "What you owe"
        } else {
            "What is in it"
        };
        assert!(text(&asked).contains(label), "{}", text(&asked));
        tap(&handle, form.instance, "form/save");
        let (minor, day) = opening(&handle, title);
        assert_eq!(minor, held.unwrap_or_default(), "{title}");
        assert_eq!(day.is_some(), held.is_some(), "{title}");
    }
}

#[test]
fn a_day_ahead_is_refused_and_an_edit_says_what_changes_before_it_saves() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "money-opening-edit");
    let account = command(
        &handle,
        "account.add",
        json!({ "title": "SBI", "type": "savings", "currency": "INR" }),
        "sbi",
    )["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    for (day, minor) in [("2026-11-01", -10_000), ("2026-11-20", -5_000)] {
        command(
            &handle,
            "transaction.add",
            json!({ "account_id": account, "posted_on": day, "amount": centraid_vault::commands::money::magnitude(minor, "USD"), "flow": centraid_vault::commands::money::flow(minor), "title": "Tea" }),
            day,
        );
    }
    let page = format!("money/account/{account}");
    let detail = open(&handle, &page, false);
    let form = first(tap(&handle, detail.instance, "menu/edit"));
    change_text(&handle, form.instance, "field/title", "SBI Savings");
    change_text(&handle, form.instance, "field/opening", "1000");
    let ahead = first(change_moment(
        &handle,
        form.instance,
        "field/opening_on",
        "2027-11-10",
    ));
    let shown = text(&ahead);
    assert!(
        shown.contains("Choose today or an earlier day.") && shown.contains("save_disabled"),
        "{shown}"
    );
    let ready = first(change_moment(
        &handle,
        form.instance,
        "field/opening_on",
        "2026-11-10",
    ));
    let shown = text(&ready);
    assert!(
        shown.contains("The balance goes from -₹150 to ₹950."),
        "{shown}"
    );
    let saved = shown_at(&tap(&handle, form.instance, "form/save"), &page);
    let shown = text(&saved);
    assert!(
        shown.contains("SBI Savings") && shown.contains("₹950"),
        "{shown}"
    );
    let undo = status_of(&saved)
        .expect("the edit is said")
        .action_selector_id
        .clone();
    tap(&handle, saved.instance, &undo);
    let held = reader(&handle)
        .run(&ACCOUNT_BY_ID, &Args::new().text("id", &account))
        .expect("the account")
        .rows
        .remove(0);
    assert_eq!((held.title.as_str(), held.opening_balance()), ("SBI", None));
}

#[test]
fn emptying_the_box_clears_a_starting_balance() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "money-opening-clear");
    let account = command(
        &handle,
        "account.add",
        json!({
            "title": "Visa", "type": "credit_card", "currency": "INR",
            "opening": "900.50", "opening_owed": true, "opening_on": "2026-11-01"
        }),
        "visa",
    )["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    let page = format!("money/account/{account}");
    let detail = open(&handle, &page, false);
    let form = first(tap(&handle, detail.instance, "menu/edit"));
    assert!(text(&form).contains("900.50"), "{}", text(&form));
    let cleared = first(change_text(&handle, form.instance, "field/opening", ""));
    assert!(
        text(&cleared).contains("The balance goes from -₹900.50 to ₹0."),
        "{}",
        text(&cleared)
    );
    tap(&handle, form.instance, "form/save");
    assert_eq!(opening(&handle, "Visa"), (0, None));
}

#[test]
fn undo_of_an_edited_card_restores_its_name_and_signed_debt_together() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "money-opening-debt-undo");
    let account = command(
        &handle,
        "account.add",
        json!({
            "title":"Visa", "type":"credit_card", "currency":"INR",
            "opening": "900.50", "opening_owed":true, "opening_on":"2026-11-01"
        }),
        "card",
    )["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    let page = format!("money/account/{account}");
    let detail = open(&handle, &page, false);
    let form = first(tap(&handle, detail.instance, "menu/edit"));
    change_text(&handle, form.instance, "field/title", "Visa Gold");
    change_text(&handle, form.instance, "field/opening", "1250");
    change_moment(&handle, form.instance, "field/opening_on", "2026-11-10");
    let saved = shown_at(&tap(&handle, form.instance, "form/save"), &page);
    assert_eq!(
        opening(&handle, "Visa Gold"),
        (-125_000, Some("2026-11-10".to_owned()))
    );
    let undo = &status_of(&saved)
        .expect("one edit is offered for Undo")
        .action_selector_id;
    tap(&handle, saved.instance, undo);
    assert_eq!(
        opening(&handle, "Visa"),
        (-90_050, Some("2026-11-01".to_owned()))
    );
}
