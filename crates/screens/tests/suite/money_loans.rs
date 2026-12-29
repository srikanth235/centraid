use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use centraid_domain::apps::money::repeats::REPEATS;
use centraid_domain::apps::money::{LOANS, SPENDING_UNCATEGORIZED, TXN_ACTIVITY, TxnSummary};
use centraid_domain::read::Args;
use centraid_vault::commands::loan::Loan;
use serde_json::json;

use super::room_support::{
    change_moment, change_option, change_text, change_text_seq, command, first, key_of, open,
    phone, reader, shown_at, status_of, tap, text,
};

fn savings(handle: &Handle) -> String {
    command(
        handle,
        "account.add",
        json!({"title": "HDFC Savings", "type": "savings", "currency": "INR",
               "opening_minor": 31_248_000, "opening_on": "2026-11-01"}),
        "savings",
    )["id"]
        .as_str()
        .expect("an id")
        .to_owned()
}

fn car(handle: &Handle, payer: Option<&str>) -> String {
    let id = command(
        handle,
        "account.add",
        json!({"title": "Car loan", "type": "loan", "currency": "INR", "opening_owed": true,
               "opening_minor": 84_000_000, "opening_on": "2026-11-20"}),
        "car",
    )["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    if let Some(payer) = payer {
        command(
            handle,
            "account.set_loan",
            json!({"id": id, "expected_rev": loans(handle)[0].revision, "terms": {
                "first_minor": 120_000_000, "annual_rate_bps": 850, "payment_minor": 1_720_000,
                "payment_day": 5, "paying_account_id": payer}}),
            "terms",
        );
    }
    id
}

fn loans(handle: &Handle) -> Vec<Loan> {
    reader(handle)
        .run(&LOANS, &Args::new().day("day", "2026-11-26"))
        .expect("the loans")
        .rows
}

fn lines(handle: &Handle) -> Vec<TxnSummary> {
    reader(handle)
        .run(&TXN_ACTIVITY, &Args::new())
        .expect("the transactions")
        .rows
}

fn undo(handle: &Handle, shown: &wire::RoomShown) {
    let selector = status_of(shown)
        .expect("what was done is said")
        .action_selector_id
        .clone();
    tap(handle, shown.instance, &selector);
}

#[test]
fn a_loan_is_added_with_its_terms_and_a_payment_that_never_clears_it_is_refused() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "money-loan-new");
    let payer = savings(&handle);
    let page = open(&handle, "money/loans", true);
    assert!(text(&page).contains("Add a loan"), "{}", text(&page));
    let form = first(tap(&handle, page.instance, "key/add"));
    assert!(text(&form).contains("What you owe"), "{}", text(&form));
    change_text(&handle, form.instance, "field/title", "Car loan");
    change_text(&handle, form.instance, "field/opening", "840000");
    let listed = shown_at(&tap(&handle, form.instance, "form/save"), "money/loans");
    let id = loans(&handle)[0].id.clone();
    let shown = text(&listed);
    assert!(
        shown.contains("₹8,40,000") && shown.contains("Add the rate and the payment"),
        "{shown}"
    );

    let account = first(tap(&handle, listed.instance, &format!("loan/{id}")));
    let form = first(tap(&handle, account.instance, "loan/terms"));
    assert_eq!(key_of(&form), format!("money/account/{id}/loan"));
    change_text(&handle, form.instance, "field/first", "1200000");
    change_text(&handle, form.instance, "field/rate", "8.5");
    let small = text(&first(change_text(
        &handle,
        form.instance,
        "field/payment",
        "5950",
    )));
    assert!(
        small.contains("A month’s interest is about ₹5,950") && small.contains("save_disabled"),
        "{small}"
    );
    change_text_seq(&handle, form.instance, "field/payment", 2, "17200");
    let ready = text(&first(change_option(
        &handle,
        form.instance,
        "field/day",
        "5",
    )));
    assert!(!ready.contains("save_disabled"), "{ready}");
    let saved = shown_at(
        &tap(&handle, form.instance, "form/save"),
        &format!("money/account/{id}"),
    );
    let terms = loans(&handle)[0].terms.clone().expect("terms");
    assert_eq!(terms.paying_account_id, Some(payer));
    assert_eq!((terms.annual_rate_bps, terms.payment_day), (850, 5));
    undo(&handle, &saved);
    assert_eq!(loans(&handle)[0].terms, None);
}

#[test]
fn a_loan_page_works_out_what_is_left_and_what_paying_more_would_save() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "money-loan-page");
    let payer = savings(&handle);
    let id = car(&handle, Some(&payer));
    let page = open(&handle, &format!("money/account/{id}"), true);
    let shown = text(&page);
    for part in [
        "Still to pay",
        "₹8,40,000",
        "₹3,60,000 of ₹12,00,000 paid",
        "₹17,200",
        "Sat 5 Dec, from HDFC Savings",
        "About ₹5,950",
        "8.5% a year",
        "About ₹1,94,540",
        "About December 2031",
        "Your lender’s figures can differ",
    ] {
        assert!(shown.contains(part), "no {part}: {shown}");
    }
    let more = text(&first(change_text(
        &handle,
        page.instance,
        "field/extra",
        "5000",
    )));
    assert!(
        more.contains(
            "Paid off about August 2030, 16 months sooner, with about ₹53,226 less interest."
        ),
        "{more}"
    );
    let listed = text(&open(&handle, "money/loans", true));
    assert!(
        listed.contains("₹17,200 on Sat 5 Dec · paid off about December 2031"),
        "{listed}"
    );
}

#[test]
fn a_loan_payment_is_a_transfer_and_an_interest_line_with_one_undo() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "money-loan-pay");
    let payer = savings(&handle);
    let id = car(&handle, Some(&payer));
    let page = open(&handle, &format!("money/account/{id}"), true);
    let sheet = first(tap(&handle, page.instance, "loan/pay"));
    let shown = text(&sheet);
    assert!(
        shown.contains(
            "₹17,200 from HDFC Savings. About ₹11,250 comes off the loan and about ₹5,950 is interest."
        ) && !shown.contains("save_disabled"),
        "{shown}"
    );
    let early = text(&first(change_moment(
        &handle,
        sheet.instance,
        "field/day",
        "2026-11-20",
    )));
    assert!(
        early.contains("Choose a day after") && early.contains("save_disabled"),
        "{early}"
    );
    change_moment(&handle, sheet.instance, "field/day", "2026-11-25");
    let paid = shown_at(
        &tap(&handle, sheet.instance, "form/save"),
        &format!("money/account/{id}"),
    );
    assert!(text(&paid).contains("₹8,28,750"), "{}", text(&paid));
    let made = lines(&handle);
    assert_eq!(made.len(), 3);
    let interest = made
        .iter()
        .find(|line| line.title == "Interest")
        .expect("the interest");
    assert_eq!(interest.amount_minor, -595_000);
    assert!(!interest.transfer && interest.category_title.as_deref() == Some("Interest"));
    let unfiled = reader(&handle)
        .run(
            &SPENDING_UNCATEGORIZED,
            &Args::new()
                .text("account", "")
                .text("from_day", "2026-11-01")
                .text("to_day", "2026-11-30"),
        )
        .expect("unfiled spending")
        .rows;
    assert!(unfiled.is_empty(), "the rest is not spending: {unfiled:?}");
    undo(&handle, &paid);
    assert!(lines(&handle).is_empty());

    let sheet = first(tap(&handle, paid.instance, "loan/pay"));
    tap(&handle, sheet.instance, "form/save");
    let page = open(&handle, &format!("money/account/{id}"), true);
    let again = text(&first(tap(&handle, page.instance, "loan/pay")));
    assert!(
        again.contains("November’s payment is already recorded") && again.contains("save_disabled"),
        "{again}"
    );
}

#[test]
fn a_loan_can_be_paid_by_a_repeat_that_comes_up_with_the_rest() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "money-loan-repeat");
    let payer = savings(&handle);
    let id = car(&handle, Some(&payer));
    let page = open(&handle, &format!("money/account/{id}"), true);
    let sheet = first(tap(&handle, page.instance, "loan/repeat"));
    let shown = text(&sheet);
    assert!(
        shown.contains("Car loan") && shown.contains("Sat 5 Dec"),
        "{shown}"
    );
    let saved = shown_at(
        &tap(&handle, sheet.instance, "form/save"),
        &format!("money/account/{id}"),
    );
    let shown = text(&saved);
    assert!(
        shown.contains("Repeats monthly") && shown.contains("₹17,200 · added for you"),
        "{shown}"
    );
    let held = reader(&handle)
        .all(&REPEATS, &Args::new())
        .expect("repeats");
    assert_eq!(held[0].account_id, payer);
    assert_eq!(held[0].term.starts_on, "2026-12-05");
    let ahead = text(&open(&handle, "money/recurring", true));
    assert!(
        ahead.contains("Later") && ahead.contains("Car loan"),
        "{ahead}"
    );
}
