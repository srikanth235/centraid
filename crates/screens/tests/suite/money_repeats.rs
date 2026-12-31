use centraid_core::Handle;
use centraid_domain::apps::money::repeats::{Mode, REPEATS, Repeat};
use centraid_domain::apps::money::{ACCOUNTS, TXN_ACTIVITY, TxnSummary};
use centraid_domain::read::Args;
use serde_json::json;

use super::room_support::{
    change_moment, change_option, change_text, command, first, open, phone, reader, shown_at,
    status_of, tap, text,
};

fn account(handle: &Handle, title: &str) -> String {
    command(
        handle,
        "account.add",
        json!({"title": title, "type": "savings", "currency": "INR"}),
        title,
    )["id"]
        .as_str()
        .expect("an id")
        .to_owned()
}

fn lines(handle: &Handle) -> Vec<TxnSummary> {
    reader(handle)
        .run(&TXN_ACTIVITY, &Args::new())
        .expect("the transactions")
        .rows
}

fn repeats(handle: &Handle) -> Vec<Repeat> {
    reader(handle)
        .all(&REPEATS, &Args::new())
        .expect("the repeats")
}

fn undo(handle: &Handle, shown: &centraid_api_proto::core_v1::RoomShown) {
    let selector = status_of(shown)
        .expect("what was done is said")
        .action_selector_id
        .clone();
    tap(handle, shown.instance, &selector);
}

#[test]
fn an_expense_and_its_repeat_are_saved_together_and_are_one_undo() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "money-repeat-new");
    account(&handle, "Everyday");
    let list = open(&handle, "money", true);
    let form = first(tap(&handle, list.instance, "key/add"));
    assert!(text(&form).contains("Never"), "{}", text(&form));
    change_text(&handle, form.instance, "field/amount", "32000");
    let asked = first(change_option(
        &handle,
        form.instance,
        "field/repeat",
        "FREQ=MONTHLY",
    ));
    assert!(text(&asked).contains("Money adds it for you on the day."));
    let unnamed = first(tap(&handle, form.instance, "form/save"));
    assert!(
        text(&unnamed).contains("Give it a name"),
        "{}",
        text(&unnamed)
    );
    change_text(&handle, form.instance, "field/title", "Rent");
    let saved = shown_at(&tap(&handle, form.instance, "form/save"), "money");
    assert!(
        text(&saved).contains("Saved. The next one is"),
        "{}",
        text(&saved)
    );
    let (made, held) = (lines(&handle), repeats(&handle));
    assert_eq!(made.len(), 1);
    assert_eq!(held[0].source_id.as_deref(), Some(made[0].id.as_str()));
    assert_eq!(held[0].term.payment.amount_minor, -3_200_000);
    assert!(held[0].effective_on > made[0].posted_on);
    undo(&handle, &saved);
    assert!(lines(&handle).is_empty() && repeats(&handle).is_empty());
}

#[test]
fn the_sheet_asks_for_the_day_and_what_happens_and_shows_the_next_three() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "money-repeat-sheet");
    account(&handle, "Everyday");
    let form = open(&handle, "money/new", false);
    change_text(&handle, form.instance, "field/amount", "990");
    change_text(&handle, form.instance, "field/title", "Gym");
    change_moment(&handle, form.instance, "field/date", "2027-01-05");
    let sheet = first(change_option(
        &handle,
        form.instance,
        "field/repeat",
        "custom",
    ));
    let shown = text(&sheet);
    for part in ["Gym", "-₹990", "The 5th", "Add it for me", "Next three"] {
        assert!(shown.contains(part), "no {part}: {shown}");
    }
    assert!(!shown.contains("Daily"), "{shown}");
    let last = text(&first(change_option(
        &handle,
        form.instance,
        "field/month_day",
        "31",
    )));
    assert!(last.contains("In a shorter month, its last day."), "{last}");
    for day in ["2027-01-31", "2027-02-28", "2027-03-31"] {
        assert!(
            last.contains(&format!("repeat/next/{day}")),
            "{day}: {last}"
        );
    }
    change_option(&handle, form.instance, "field/when_due", "ask");
    let back = text(&first(tap(&handle, form.instance, "form/save")));
    assert!(back.contains("Money asks you on the day."), "{back}");
    tap(&handle, form.instance, "form/save");
    assert!(lines(&handle).is_empty(), "nothing is written ahead");
    let held = repeats(&handle).remove(0);
    assert_eq!(held.term.mode, Mode::Ask);
    assert_eq!(held.term.rrule, "FREQ=MONTHLY;BYMONTHDAY=31");
    assert_eq!(
        held.next_three("2027-01-01"),
        ["2027-01-31", "2027-02-28", "2027-03-31"]
    );
}

#[test]
fn a_transfer_repeats_between_the_same_accounts() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "money-repeat-transfer");
    let from = account(&handle, "Salary");
    let to = account(&handle, "Savings");
    let form = open(&handle, "money/new/repeating", false);
    assert!(text(&form).contains("New repeating transaction"));
    change_option(&handle, form.instance, "field/direction", "transfer");
    change_option(&handle, form.instance, "field/from", &from);
    change_text(&handle, form.instance, "field/amount", "5000");
    tap(&handle, form.instance, "form/save");
    let held = repeats(&handle).remove(0);
    assert_eq!(held.account_id, from);
    assert_eq!(held.to_account_id.as_deref(), Some(to.as_str()));
    assert_eq!(lines(&handle).len(), 2);
}

#[test]
fn a_payment_already_there_can_repeat_and_its_page_leads_to_the_repeat() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "money-repeat-from");
    let from = account(&handle, "Everyday");
    let id = "01900000-0000-7000-8000-0000000000a1";
    command(
        &handle,
        "transaction.add",
        json!({"id": id, "account_id": from, "title": "Netflix", "posted_on": "2026-10-09", "amount": "649.00", "flow": "out"}),
        "netflix",
    );
    let page = open(&handle, &format!("money/txn/{id}"), false);
    assert!(text(&page).contains(r#"fact "Repeat" "Never""#));
    let sheet = first(tap(&handle, page.instance, "fact/repeat"));
    assert!(text(&sheet).contains("The 9th"), "{}", text(&sheet));
    tap(&handle, sheet.instance, "form/save");
    let held = repeats(&handle).remove(0);
    assert_eq!(held.source_id.as_deref(), Some(id));
    assert_eq!(lines(&handle).len(), 1, "no month is made up");
    let page = open(&handle, &format!("money/txn/{id}"), false);
    let shown = text(&page);
    assert!(shown.contains(r#"fact "Repeat" "Monthly""#), "{shown}");

    let form = first(tap(&handle, page.instance, "fact/repeat"));
    change_text(&handle, form.instance, "field/amount", "799");
    tap(&handle, form.instance, "form/save");
    let changed = repeats(&handle).remove(0);
    assert_eq!(changed.term.payment.amount_minor, -79_900);
    let form = open(&handle, &format!("money/repeat/{}", held.id), false);
    tap(&handle, form.instance, "repeat/stop");
    assert!(repeats(&handle).is_empty());
}

#[test]
fn a_payment_that_asks_waits_for_add_change_or_skip() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "money-repeat-due");
    let from = account(&handle, "Everyday");
    let days = ["2026-11-26", "2026-11-19", "2026-11-12"];
    command(
        &handle,
        "transaction.add_repeat",
        json!({"id": "01900000-0000-7000-8000-0000000000b1", "account_id": from, "term": {
            "starts_on": days[2], "rrule": "FREQ=WEEKLY", "mode": "ask",
            "payment": {"title": "Cook", "amount": "1500.00", "flow": "out"}
        }}),
        "cook",
    );
    let list = open(&handle, "money/review", false);
    assert!(
        text(&list).contains("3 payments to answer"),
        "{}",
        text(&list)
    );
    let page = first(tap(&handle, list.instance, "due/waiting"));
    let at = |day: &str| format!("01900000-0000-7000-8000-0000000000b1/{day}");

    tap(&handle, page.instance, &format!("due/add/{}", at(days[2])));
    tap(&handle, page.instance, &format!("due/skip/{}", at(days[1])));
    let form = first(tap(
        &handle,
        page.instance,
        &format!("due/change/{}", at(days[0])),
    ));
    change_text(&handle, form.instance, "field/amount", "1800");
    let answered = shown_at(&tap(&handle, form.instance, "form/save"), "money/due");
    assert!(
        text(&answered).contains("No payment is waiting for you"),
        "{}",
        text(&answered)
    );
    let amounts: Vec<(String, i64)> = lines(&handle)
        .into_iter()
        .map(|line| (line.posted_on, line.amount_minor))
        .collect();
    assert_eq!(
        amounts,
        [
            (days[0].to_owned(), -180_000),
            (days[2].to_owned(), -150_000)
        ]
    );
    undo(&handle, &answered);
    assert_eq!(lines(&handle).len(), 1);
    let again = open(&handle, "money/due", false);
    assert!(text(&again).contains(&at(days[0])), "{}", text(&again));
    assert_eq!(
        reader(&handle)
            .run(&ACCOUNTS, &Args::new())
            .expect("the accounts")
            .rows
            .len(),
        1
    );
}

#[test]
fn coming_up_joins_repeats_and_charges_that_look_monthly_up_to_the_end_of_the_month() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "money-coming-up");
    let from = account(&handle, "Everyday");
    let to = account(&handle, "Savings");
    command(
        &handle,
        "follow.statement",
        json!({
            "origin": {"ref": "statement", "label": "Everyday", "fills": from},
            "records": (["2026-08-29", "2026-09-29", "2026-10-29"].map(|day| json!({
                "external_id": day,
                "fields": {"title": "Internet", "posted_on": day, "amount": "1199.00", "flow": "out"}
            })))
        }),
        "statement",
    );
    let repeat = |id: &str, to: Option<&str>, day: &str, rule: &str, title: &str, minor: i64| {
        command(
            &handle,
            "transaction.add_repeat",
            json!({"id": id, "account_id": from, "to_account_id": to, "term": {
                "starts_on": day, "rrule": rule, "mode": "auto",
                "payment": {"title": title, "amount": centraid_vault::commands::money::magnitude(minor, "USD"), "flow": centraid_vault::commands::money::flow(minor)}
            }}),
            title,
        );
    };
    let (rent, pay, yearly) = (
        "01900000-0000-7000-8000-0000000000c1",
        "01900000-0000-7000-8000-0000000000c2",
        "01900000-0000-7000-8000-0000000000c3",
    );
    repeat(rent, None, "2026-11-27", "FREQ=MONTHLY", "Rent", -3_200_000);
    repeat(pay, None, "2026-11-30", "FREQ=MONTHLY", "Salary", 9_400_000);
    repeat(
        yearly,
        None,
        "2027-05-05",
        "FREQ=YEARLY",
        "Insurance",
        -500_000,
    );
    repeat(
        "01900000-0000-7000-8000-0000000000c4",
        Some(&to),
        "2026-11-28",
        "FREQ=MONTHLY",
        "Transfer",
        -1_000_000,
    );
    let page = open(&handle, "money/recurring", true);
    let shown = text(&page);
    for part in [
        "By Mon 30 Nov",
        "₹33,199",
        "₹94,000",
        "repeats monthly",
        "-₹1,199 · Sun 29 Nov · Looks monthly",
        "Everyday to Savings",
        "Later",
        "repeats yearly",
    ] {
        assert!(shown.contains(part), "no {part}: {shown}");
    }
    let skipped = first(tap(
        &handle,
        page.instance,
        &format!("ahead/{rent}/2026-11-27/skip"),
    ));
    let after = text(&skipped);
    assert!(
        after.contains("₹1,199") && !after.contains("₹33,199"),
        "{after}"
    );
    undo(&handle, &skipped);
    let again = open(&handle, "money/recurring", true);
    assert!(text(&again).contains("₹33,199"), "{}", text(&again));

    let line = lines(&handle)
        .into_iter()
        .find(|line| line.posted_on == "2026-10-29")
        .expect("the last charge");
    let sheet = first(tap(
        &handle,
        again.instance,
        &format!("ahead/{}/2026-11-29/repeat", line.id),
    ));
    let saved = shown_at(
        &tap(&handle, sheet.instance, "form/save"),
        "money/recurring",
    );
    let joined = text(&saved);
    assert!(!joined.contains("Looks monthly"), "{joined}");
    assert!(joined.contains("₹33,199"), "counted once: {joined}");
}
