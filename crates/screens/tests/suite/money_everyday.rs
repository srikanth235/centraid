//! What a member meets in Money day to day: what a month is compared with, how a transaction is
//! filed, and what a page says when something is missing.

use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use centraid_domain::apps::money as reads;
use centraid_domain::read::Args;
use serde_json::json;

use super::room_support::{
    change_option, change_text, command, first, key_of, open, phone, reader, shown_at, status_of,
    tap, text,
};
use super::search_rows::searched_from;

fn id(handle: &Handle, name: &str, input: serde_json::Value, key: &str) -> String {
    command(handle, name, input, key)["id"]
        .as_str()
        .expect("an id")
        .to_owned()
}

fn cash(handle: &Handle) -> String {
    id(
        handle,
        "account.add",
        json!({ "title": "Cash", "type": "checking", "currency": "USD" }),
        "cash",
    )
}

fn paid(handle: &Handle, account: &str, title: &str, day: &str, minor: i64) -> String {
    id(
        handle,
        "transaction.add",
        json!({ "account_id": account, "posted_on": day, "amount": centraid_vault::commands::money::magnitude(minor, "USD"), "flow": centraid_vault::commands::money::flow(minor), "title": title }),
        &format!("{title}-{day}-{minor}"),
    )
}

fn category(handle: &Handle, title: &str, group: Option<&str>) -> String {
    let mut input = json!({ "title": title });
    if let Some(group) = group {
        input["parent_id"] = json!(group);
    }
    id(handle, "category.add", input, title)
}

fn line<'a>(page: &'a str, part: &str) -> &'a str {
    page.lines()
        .find(|line| line.contains(part))
        .unwrap_or_else(|| panic!("no {part}:\n{page}"))
}

fn filed_under(handle: &Handle, txn: &str) -> Vec<String> {
    reader(handle)
        .run(&reads::TXN_SPLITS, &Args::new().text("txn", txn))
        .expect("the parts")
        .rows
        .into_iter()
        .map(|part| part.category_id)
        .collect()
}

#[test]
fn activity_updates_day_headings_at_midnight_without_changing_the_transactions() {
    use super::promise_support::{clock, send};
    let dir = tempfile::tempdir().expect("tempdir");
    let clock = clock();
    let handle = super::room_support::phone_at(dir.path(), "money-midnight", clock.clone());
    let account = cash(&handle);
    paid(&handle, &account, "Bus", "2026-11-26", -200);
    paid(&handle, &account, "Train", "2026-11-27", -500);
    let page = open(&handle, "money", true);
    let tick = |page: &wire::RoomShown| {
        send(
            &handle,
            page,
            wire::room_event::Kind::Minute(wire::RoomMinute {}),
        )
    };
    let before = text(&page);
    assert!(
        before.contains("Today") && before.contains("Tomorrow"),
        "{before}"
    );
    assert!(page.room.as_ref().expect("room").tells_time);
    assert!(tick(&page).shown.is_empty());
    clock.advance_days(1);
    let next = first(tick(&page));
    assert_eq!(next.instance, page.instance);
    assert_eq!(
        text(&next),
        before
            .replace("Today", "Yesterday")
            .replace("Tomorrow", "Today")
    );
    assert!(tick(&next).shown.is_empty());
}

#[test]
fn an_activity_page_is_consumed_once_even_when_the_last_day_changes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "money-page-once");
    let account = cash(&handle);
    for day in ["2026-11-08", "2026-11-09"] {
        for price in 1..=60 {
            paid(&handle, &account, "Lunch", day, -price);
        }
    }
    super::paging::assert_three_pages_once(&handle, "money", "row #row/");
}

#[test]
fn a_month_is_compared_only_with_the_budgets_it_has() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "money-budgeted-only");
    let account = cash(&handle);
    let groceries = category(&handle, "Market food", None);
    let rent = category(&handle, "Home rent", None);
    for (title, minor, category) in [("Market", -1_000, &groceries), ("Flat", -90_000, &rent)] {
        command(
            &handle,
            "transaction.add",
            json!({ "account_id": account, "posted_on": "2026-11-20", "amount": centraid_vault::commands::money::magnitude(minor, "USD"), "flow": centraid_vault::commands::money::flow(minor), "title": title, "category_id": category }),
            title,
        );
    }
    let page = text(&open(&handle, "money", true));
    assert!(!page.contains("Budgets $"), "{page}");
    command(
        &handle,
        "budget.set",
        json!({ "category_id": groceries, "month": "2026-11", "currency": "USD", "amount": "50.00"}),
        "budget",
    );
    let page = text(&open(&handle, "money", true));
    assert!(page.contains("Budgets $50.00 · Left $40.00"), "{page}");
    assert!(!page.contains("Over"), "{page}");
}

#[test]
fn activity_spending_and_plans_include_every_budget_across_pages() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "budget-pages");
    let account = cash(&handle);
    for index in 0..201 {
        let id = category(&handle, &format!("Category {index}"), None);
        command(
            &handle,
            "budget.set",
            json!({"category_id":id,"month":"2026-11","currency":"USD","amount": "1.00"}),
            &format!("budget-{index}"),
        );
        if index == 200 {
            command(
                &handle,
                "transaction.add",
                json!({"title":"Book","account_id":account,"category_id":id,"posted_on":"2026-11-20","amount": "0.70", "flow": "out"}),
                "book",
            );
        }
    }
    let activity = text(&open(&handle, "money", true));
    assert!(
        activity.contains("Budgets $201.00 · Left $200.30"),
        "{activity}"
    );
    let spending = text(&open(&handle, "money/spending", true));
    assert!(spending.contains("$201.00"), "{spending}");
    let plans = text(&open(&handle, "money/budgets", false));
    assert_eq!(plans.matches("row #budget/").count(), 201);
}

#[test]
fn a_new_transaction_without_an_account_says_what_save_waits_for() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "money-no-account");
    let form = text(&open(&handle, "money/new", false));
    let add = line(&form, "#field/add_account");
    assert!(
        add.contains("Add an account") && add.contains("cash or bank account"),
        "{form}"
    );
    assert!(add.contains("Check the currency (USD)"), "{form}");
    assert!(line(&form, "#field/amount").contains("focus"), "{form}");
    assert!(form.contains("save_disabled"), "{form}");
    cash(&handle);
    let form = text(&open(&handle, "money/new", false));
    assert!(!form.contains("#field/add_account"), "{form}");
    assert!(line(&form, "#field/amount").contains("focus"), "{form}");
}

#[test]
fn importing_is_direct_from_more_and_the_unexpanded_form_and_export_still_warns() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "money-import-entries");
    for key in ["money", "money/cashflow", "money/spending"] {
        let page = open(&handle, key, true);
        assert!(line(&text(&page), "#more/import").contains("Import statement"));
        let import = first(tap(&handle, page.instance, "more/import"));
        assert_eq!(key_of(&import), "money/import-csv");
    }
    let page = open(&handle, "money", true);
    let export = first(tap(&handle, page.instance, "more/export"));
    assert_eq!(key_of(&export), "money/export");
    assert!(text(&export).contains("Anyone who opens it can read it."));
    for with_cash in [false, true] {
        if with_cash {
            cash(&handle);
        }
        let page = open(&handle, "money/new", false);
        let drawn = text(&page);
        assert_eq!(drawn.matches("Import statement").count(), 1, "{drawn}");
        assert!(drawn.find("#new/import").unwrap() < drawn.find("#field/amount").unwrap());
        let import = first(tap(&handle, page.instance, "new/import"));
        assert_eq!(key_of(&import), "money/import-csv");
    }
}

#[test]
fn a_transaction_without_a_payee_says_so_wherever_it_is_named() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "money-no-payee");
    let account = cash(&handle);
    let txn = paid(&handle, &account, "", "2026-11-26", -1_250);
    for (key, root) in [
        ("money".to_owned(), true),
        ("money/review".to_owned(), false),
        (format!("money/txn/{txn}"), false),
        (format!("money/account/{account}"), false),
    ] {
        let page = text(&open(&handle, &key, root));
        assert!(page.contains("\"No payee\""), "{key}: {page}");
    }
}

#[test]
fn a_rule_and_a_budget_start_without_a_category_and_pick_one_from_the_groups() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "money-pick-category");
    cash(&handle);
    let food = category(&handle, "Food shops", None);
    let groceries = category(&handle, "Greengrocer", Some(&food));
    for (key, field, typed) in [
        ("money/rules/new", "field/text", "MARKET"),
        ("money/budget/new", "field/amount", "50"),
    ] {
        let form = open(&handle, key, false);
        let typed = text(&first(change_text(&handle, form.instance, field, typed)));
        assert!(
            line(&typed, "#field/category").contains("Choose category"),
            "{typed}"
        );
        assert!(typed.contains("save_disabled"), "{key}: {typed}");
        let list = first(tap(&handle, form.instance, "field/category"));
        let shown = text(&list);
        assert!(shown.contains("\"Food shops\""), "{shown}");
        assert!(!shown.contains(&format!("pick/{food}")), "{shown}");
        let back = shown_at(
            &tap(&handle, list.instance, &format!("pick/{groceries}")),
            key,
        );
        let back = text(&back);
        assert!(
            line(&back, "#field/category").contains("Greengrocer"),
            "{back}"
        );
        assert!(!back.contains("save_disabled"), "{key}: {back}");
    }
}

#[test]
fn filing_one_payment_offers_the_payees_others_and_one_undo_takes_all_back() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "money-same-for-all");
    let account = cash(&handle);
    let groceries = category(&handle, "Market food", None);
    let corner: Vec<String> = [1, 2, 3]
        .map(|day| {
            paid(
                &handle,
                &account,
                "Corner Grocer",
                &format!("2026-11-0{day}"),
                -500,
            )
        })
        .to_vec();
    let other = paid(&handle, &account, "Bookshop", "2026-11-04", -900);

    let review = open(&handle, "money/review", false);
    let sheet = first(tap(
        &handle,
        review.instance,
        &format!("review/category/{}", corner[0]),
    ));
    let shown = text(&sheet);
    assert!(line(&shown, "Corner Grocer").contains("$5.00"), "{shown}");
    let page = shown_at(
        &tap(&handle, sheet.instance, &format!("pick/{groceries}")),
        "money/review",
    );
    let said = status_of(&page).expect("what was filed is said").clone();
    assert_eq!(said.sentence, "Filed under Market food");
    assert_eq!(said.action_label, "Do the same for all Corner Grocer");

    let page = shown_at(
        &tap(&handle, page.instance, &said.action_selector_id),
        "money/review",
    );
    let said = status_of(&page).expect("the offer is said").clone();
    assert_eq!(said.sentence, "All Corner Grocer filed under Market food");
    for txn in &corner {
        assert_eq!(filed_under(&handle, txn), std::slice::from_ref(&groceries));
    }
    assert!(filed_under(&handle, &other).is_empty());

    tap(&handle, page.instance, &said.action_selector_id);
    for txn in &corner {
        assert!(filed_under(&handle, txn).is_empty(), "{txn}");
    }
}

#[test]
fn the_last_payment_of_a_payee_is_filed_without_an_offer() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "money-nothing-to-repeat");
    let account = cash(&handle);
    let groceries = category(&handle, "Market food", None);
    let txn = paid(&handle, &account, "Corner Grocer", "2026-11-01", -500);
    paid(&handle, &account, "", "2026-11-02", -700);
    let sheet = open(&handle, &format!("money/txn/{txn}/category"), false);
    let answer = tap(&handle, sheet.instance, &format!("pick/{groceries}"));
    let said = answer
        .shown
        .iter()
        .find_map(status_of)
        .expect("what was filed is said");
    assert_eq!(said.action_label, "Undo");
}

#[test]
fn budgets_are_named_budgets_and_a_new_one_opens_from_the_plus() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "money-budget-words");
    let groceries = category(&handle, "Market food", None);
    let list = open(&handle, "money/budgets", false);
    assert!(!text(&list).contains("#field/"), "{}", text(&list));
    let form = first(tap(&handle, list.instance, "key/add"));
    assert_eq!(form.room.as_ref().expect("a room").key, "money/budget/new");
    let picked = first(tap(&handle, form.instance, "field/category"));
    tap(&handle, picked.instance, &format!("pick/{groceries}"));
    change_text(&handle, form.instance, "field/amount", "50");
    let back = shown_at(&tap(&handle, form.instance, "form/save"), "money/budgets");
    let back = text(&back);
    assert!(
        back.contains("Market food") && back.contains("$50.00"),
        "{back}"
    );
    let sheet = text(&open(
        &handle,
        &format!("money/budget/{groceries}/2026-11/USD"),
        false,
    ));
    for page in [back, sheet] {
        assert!(!page.to_lowercase().contains("target"), "{page}");
    }
}

#[test]
fn money_in_is_green_with_a_plus_and_money_out_is_plain_on_every_page() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "money-one-sign-rule");
    let account = cash(&handle);
    let pay = paid(&handle, &account, "Salary", "2026-11-20", 100_000);
    paid(&handle, &account, "Rent", "2026-11-21", -40_000);
    for (key, root) in [
        ("money".to_owned(), true),
        (format!("money/account/{account}"), false),
    ] {
        let page = text(&open(&handle, &key, root));
        assert!(
            line(&page, "\"Salary\"").contains("+$1,000.00"),
            "{key}: {page}"
        );
        assert!(line(&page, "\"Salary\"").contains(":net"), "{key}: {page}");
        assert!(!line(&page, "\"Rent\"").contains(":net"), "{key}: {page}");
    }
    let detail = text(&open(&handle, &format!("money/txn/{pay}"), false));
    assert!(detail.contains("+$1,000.00"), "{detail}");
    let flow = text(&open(&handle, "money/cashflow", true));
    assert!(flow.contains("+$600.00"), "{flow}");
}

#[test]
fn an_archived_account_stands_in_its_own_group() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "money-archived-account");
    let account = cash(&handle);
    command(
        &handle,
        "flag.set",
        json!({ "ids": [account], "flag": "archived" }),
        "archive",
    );
    let page = text(&open(&handle, "money/accounts", false));
    assert!(page.contains("#section/archived \"Archived\""), "{page}");
    assert!(!page.contains("#section/on-budget"), "{page}");
    assert!(!page.contains("closed"), "{page}");
}

#[test]
fn a_statement_that_does_not_agree_says_which_way_and_leads_to_its_days() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "money-statement-off");
    let account = id(
        &handle,
        "account.add",
        json!({ "title": "Everyday", "type": "checking", "currency": "USD", "opening": "100.00", "opening_on": "2026-10-01" }),
        "everyday",
    );
    paid(&handle, &account, "Bread", "2026-10-10", -1_000);
    paid(&handle, &account, "Rent", "2026-11-05", -2_000);
    paid(&handle, &account, "Later", "2026-11-25", -300);
    for (day, balance) in [("2026-10-31", 9_000), ("2026-11-20", 11_825)] {
        command(
            &handle,
            "checkpoint.add",
            json!({ "account_id": account, "day": day, "balance": centraid_vault::commands::money::decimal(balance, "USD")}),
            day,
        );
    }
    let list = text(&open(&handle, "money/accounts", false));
    assert!(
        list.contains("$48.25 less than your statement of Fri 20 Nov"),
        "{list}"
    );
    let page = open(&handle, &format!("money/account/{account}"), false);
    let days = first(tap(&handle, page.instance, "statement/days"));
    let days = text(&days);
    assert!(
        days.contains("$118.25") && days.contains("$70.00"),
        "{days}"
    );
    assert!(days.contains("\"Rent\""), "{days}");
    assert!(
        !days.contains("\"Bread\"") && !days.contains("\"Later\""),
        "{days}"
    );
}

#[test]
fn a_deleted_category_counts_what_it_leaves_and_its_group_can_be_renamed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "money-delete-category");
    let account = cash(&handle);
    let food = category(&handle, "Food shops", None);
    let groceries = category(&handle, "Greengrocer", Some(&food));
    let txn = id(
        &handle,
        "transaction.add",
        json!({ "account_id": account, "posted_on": "2026-11-20", "amount": "5.00", "flow": "out", "title": "Market", "category_id": groceries }),
        "market",
    );
    let list = open(&handle, "money/categories", false);
    let shown = text(&list);
    assert!(shown.contains(&format!("#group/{food}/rename")), "{shown}");
    let rename = first(tap(&handle, list.instance, &format!("group/{food}/rename")));
    assert!(
        text(&rename).contains("\"Food shops\""),
        "{}",
        text(&rename)
    );

    let asked = open(
        &handle,
        &format!("money/category/{groceries}/delete"),
        false,
    );
    let said = text(&asked);
    assert!(said.contains("Delete “Greengrocer”?"), "{said}");
    assert!(
        said.contains("1 transaction moves to “No category”."),
        "{said}"
    );
    assert!(said.contains("This can’t be undone."), "{said}");
    let done = tap(&handle, asked.instance, "confirm/yes");
    let line = done
        .shown
        .iter()
        .find_map(status_of)
        .expect("the deletion is said");
    assert_eq!(line.sentence, "“Greengrocer” deleted");
    assert!(line.action_selector_id.is_empty());
    assert!(filed_under(&handle, &txn).is_empty());
}

#[test]
fn a_new_category_can_join_a_group() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "money-category-group");
    let food = category(&handle, "Food shops", None);
    category(&handle, "Greengrocer", Some(&food));
    let form = open(&handle, "money/categories/new", false);
    change_text(&handle, form.instance, "field/name", "Eating out");
    change_option(&handle, form.instance, "field/group/choice", &food);
    tap(&handle, form.instance, "form/save");
    let page = text(&open(&handle, "money/categories", false));
    let group = page.find("\"Food shops\"").expect("the group");
    let shown = &page[group..];
    assert!(
        shown.find("\"Eating out\"") < shown[1..].find("#section/group/").map(|at| at + 1)
            || !shown[1..].contains("#section/group/"),
        "{page}"
    );
}

#[test]
fn an_amount_that_is_too_large_says_so_and_the_party_label_and_hint_follow_the_direction() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "money-too-large");
    cash(&handle);
    let form = open(&handle, "money/new", false);
    let shown = text(&first(change_text(
        &handle,
        form.instance,
        "field/amount",
        "99999999999999999999",
    )));
    assert!(shown.contains("That amount is too large."), "{shown}");
    assert!(!shown.contains("Check the commas"), "{shown}");
    let payee = line(&shown, "#field/title");
    assert!(
        payee.contains("Payee") && payee.contains("Who you paid"),
        "{shown}"
    );
    let income = text(&first(change_option(
        &handle,
        form.instance,
        "field/direction/choice",
        "income",
    )));
    let payer = line(&income, "#field/title");
    assert!(
        payer.contains("Payer") && payer.contains("Who paid you"),
        "{income}"
    );
    let expense = text(&first(change_option(
        &handle,
        form.instance,
        "field/direction/choice",
        "expense",
    )));
    assert_eq!(line(&expense, "#field/title"), payee);
}

#[test]
fn an_empty_money_offers_a_statement_and_a_transaction_on_every_tab() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "money-first-open");
    for key in ["money", "money/spending", "money/cashflow"] {
        let page = text(&open(&handle, key, true));
        assert!(page.contains("Import statement"), "{key}: {page}");
        assert!(page.contains("#first/money/also"), "{key}: {page}");
    }
    let page = text(&open(&handle, "money", true));
    assert!(
        !page.contains("Select"),
        "nothing to select from yet: {page}"
    );
}

#[test]
fn cash_flow_starts_with_the_first_month_that_has_money_in_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "money-first-month");
    let account = cash(&handle);
    paid(&handle, &account, "Tea", "2026-10-03", -500);
    paid(&handle, &account, "Tea", "2026-11-03", -500);
    let page = open(&handle, "money/cashflow", true);
    let room = page.room.expect("a room");
    let Some(wire::room::State::Ready(ready)) = room.state else {
        panic!("not ready");
    };
    assert_eq!(chart_ticks(&ready.blocks), Some(2));
}

#[test]
fn a_search_says_that_it_leaves_the_filter_out_and_finds_what_the_filter_hides() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "money-search-filter");
    let account = cash(&handle);
    let groceries = category(&handle, "Market food", None);
    command(
        &handle,
        "transaction.add",
        json!({ "account_id": account, "posted_on": "2026-11-20", "amount": "5.00", "flow": "out", "title": "Market", "category_id": groceries }),
        "market",
    );
    paid(&handle, &account, "Kiosk", "2026-11-21", -300);
    let said = "Searching all transactions, without the filter";

    let plain = open(&handle, "money", true);
    let found = searched_from(&handle, &plain, "market");
    assert!(found.contains("Market") && !found.contains(said), "{found}");

    let page = open(&handle, "money", true);
    let filtered = first(tap(&handle, page.instance, "filter/uncategorized"));
    let list = text(&filtered);
    assert!(
        list.contains("Kiosk") && !list.contains("\"Market\""),
        "{list}"
    );
    let found = searched_from(&handle, &filtered, "market");
    assert!(found.contains(said) && found.contains("Market"), "{found}");
}

fn chart_ticks(blocks: &[wire::RoomBlock]) -> Option<usize> {
    blocks.iter().find_map(|block| match block.kind.as_ref()? {
        wire::room_block::Kind::Chart(chart) => Some(chart.x_ticks.len()),
        wire::room_block::Kind::Section(section) => chart_ticks(&section.blocks),
        _ => None,
    })
}

#[test]
fn bill_reminder_accepts_manual_dates_checks_the_lead_and_opens_its_task() {
    use super::room_support::change_moment;
    use centraid_domain::apps::reminders;

    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "manual-bill");
    let open_bills = || {
        reader(&handle)
            .run(&reminders::OPEN_BILLS, &Args::new())
            .expect("bills")
            .rows
    };
    let recurring = open(&handle, "money/recurring", true);
    let sheet = first(tap(&handle, recurring.instance, "bill/new"));
    assert_eq!(key_of(&sheet), "money/bill/new");
    change_text(&handle, sheet.instance, "field/title", "Pay utilities");
    change_text(&handle, sheet.instance, "field/notes", "Customer 805");
    let invalid = first(change_moment(
        &handle,
        sheet.instance,
        "field/due",
        "2026-11-26",
    ));
    assert!(
        text(&invalid).contains("save_disabled"),
        "{}",
        text(&invalid)
    );
    change_moment(&handle, sheet.instance, "field/due", "2026-12-16");
    change_option(&handle, sheet.instance, "field/alert/choice", "3");
    let returned = shown_at(
        &tap(&handle, sheet.instance, "form/save"),
        "money/recurring",
    );
    assert!(
        text(&returned).contains("Pay utilities"),
        "{}",
        text(&returned)
    );
    let bills = open_bills();
    assert_eq!(bills.len(), 1);
    let bill = &bills[0];
    assert_eq!(bill.due.as_deref(), Some("2026-12-16"));
    assert_eq!(bill.description.as_deref(), Some("Customer 805"));
    let alerts = reader(&handle)
        .run(
            &reminders::REMINDERS,
            &Args::new().text("task_id", &bill.id),
        )
        .expect("alerts");
    assert_eq!(alerts.rows[0].offset_min, 4320);
    let task = first(tap(
        &handle,
        returned.instance,
        &format!("bill/{}", bill.id),
    ));
    assert_eq!(key_of(&task), format!("reminders/task/{}", bill.id));
    command(
        &handle,
        "task.edit",
        json!({"id":bill.id,"due":"2026-12-20","reminders":[0]}),
        "reschedule",
    );
    assert_eq!(open_bills()[0].due.as_deref(), Some("2026-12-20"));
    command(&handle, "task.complete", json!({"id":bill.id}), "complete");
    assert!(open_bills().is_empty());
}

#[test]
fn bill_reminder_uses_an_imported_charge_without_posting_or_duplicating_it() {
    use centraid_domain::apps::reminders;

    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "statement-bill");
    let account = cash(&handle);
    command(
        &handle,
        "follow.statement",
        json!({
            "origin":{"ref":"bill-ref","label":"Checking","fills":account},
            "records":(["2026-08-28","2026-09-28","2026-10-28"].map(|day|json!({
                 "external_id":format!("csv:{day}"),"fields":{"title":"Cloud storage","posted_on":day,"amount": "12.50", "flow": "out"}
            })))
        }),
        "statement",
    );
    let bills = || {
        reader(&handle)
            .run(&reminders::OPEN_BILLS, &Args::new())
            .expect("bills")
            .rows
    };
    let charges = || {
        reader(&handle)
            .run(&reads::TXN_ACTIVITY, &Args::new())
            .expect("charges")
            .rows
    };
    assert_eq!(charges().len(), 3);
    let latest = charges()[0].id.clone();
    let bill = format!("ahead/{latest}/2026-11-28/bill");
    let page = open(&handle, "money/recurring", true);
    let sheet = first(tap(&handle, page.instance, &bill));
    assert!(
        text(&sheet).contains("Pay Cloud storage"),
        "{}",
        text(&sheet)
    );
    assert!(bills().is_empty());
    let cancelled = shown_at(
        &tap(&handle, sheet.instance, "form/cancel"),
        "money/recurring",
    );
    assert!(bills().is_empty());
    let sheet = first(tap(&handle, cancelled.instance, &bill));
    let saved = shown_at(
        &tap(&handle, sheet.instance, "form/save"),
        "money/recurring",
    );
    let held = bills();
    assert_eq!(held.len(), 1);
    assert_eq!(held[0].due.as_deref(), Some("2026-11-28"));
    let again = first(tap(&handle, saved.instance, &bill));
    change_text(&handle, again.instance, "field/title", "Cloud subscription");
    let refused = first(tap(&handle, again.instance, "form/save"));
    assert!(status_of(&refused).is_some_and(|status| status.refused));
    assert_eq!(bills().len(), 1);
    assert_eq!(charges().len(), 3);
}

#[test]
fn keep_in_touch_and_bill_reminders_share_the_phone_schedule_and_open_the_right_item() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "alert-targets");
    let person = id(
        &handle,
        "person.add",
        json!({"title":"Rosa Stone", "cadence_days":14}),
        "rosa",
    );
    command(
        &handle,
        "reminder.add",
        json!({"entity_id":person, "cadence":true,"offset_min":0}),
        "consent",
    );
    let bill = id(
        &handle,
        "task.add",
        json!({
            "title":"Pay utilities","due":"2026-12-16","reminders":[4320],"capture":{"tags":["bill"]}
        }),
        "utilities",
    );
    let bills = open(&handle, "money/recurring", true);
    let sheet = first(tap(&handle, bills.instance, "bill/new"));
    change_text(&handle, sheet.instance, "field/title", "Pay rent");
    super::room_support::change_moment(&handle, sheet.instance, "field/due", "2026-12-16");
    change_option(&handle, sheet.instance, "field/alert/choice", "7");
    tap(&handle, sheet.instance, "form/save");
    let ask = |kind| {
        let wire::response::Kind::Notify(answer) = handle
            .call(&wire::Request {
                kind: Some(wire::request::Kind::Notify(wire::NotifyRequest {
                    kind: Some(kind),
                })),
            })
            .expect("notify")
            .kind
            .expect("notify answer")
        else {
            panic!("notify answer")
        };
        answer
    };
    let schedule = ask(wire::notify_request::Kind::Launched(wire::NotifyLaunched {
        pending_cap: 64,
        button_cap: 4,
        zone: "Asia/Kolkata".to_owned(),
        locale: "en".to_owned(),
        ..Default::default()
    }))
    .schedule
    .expect("the schedule");
    let contact = schedule
        .all
        .iter()
        .find(|p| p.entity_id == person)
        .expect("contact alert");
    assert_eq!(contact.body, "Time to get in touch");
    assert_eq!(contact.category_id, "alert.person");
    assert!(contact.open_url.contains(&person));
    assert!(
        contact.fire_local.starts_with("2026-12-10T09:00"),
        "{}",
        contact.fire_local
    );
    let pay = schedule
        .all
        .iter()
        .find(|p| p.entity_id == bill)
        .expect("bill alert");
    assert_eq!(pay.category_id, "alert.task");
    assert!(pay.open_url.contains(&bill));
    assert!(
        pay.fire_local.starts_with("2026-12-13T09:00"),
        "{}",
        pay.fire_local
    );
    let rent = schedule
        .all
        .iter()
        .find(|p| p.title == "Pay rent")
        .expect("week-ahead bill");
    assert_eq!(rent.fire_local, "2026-12-09T09:00");
    assert_eq!(
        centraid_vault::clock::format_iso_ms(rent.fire_at_ms),
        "2026-12-09T03:30:00.000Z"
    );
    assert!(rent.follows_device_zone);
    let task = text(&open(
        &handle,
        &format!("reminders/task/{}", rent.entity_id),
        true,
    ));
    assert!(task.contains("1 week before"), "{task}");
    assert!(!task.contains("10,080 min before"), "{task}");
    ask(wire::notify_request::Kind::Scheduled(
        wire::NotificationsScheduled {
            permission: wire::NotificationPermission::Denied as i32,
            ..Default::default()
        },
    ));
    for page in ["money/recurring".to_owned(), format!("person/{person}")] {
        let shown = text(&open(&handle, &page, true));
        assert!(shown.contains("Notifications are off"), "{shown}");
        assert!(shown.contains("alerts/settings"), "{shown}");
    }
}

#[test]
fn money_date_pickers_persist_posting_value_and_statement_balance_dates() {
    use super::room_support::{change_flag, change_moment};

    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "money-date-pickers");
    let account = cash(&handle);
    let txn = paid(&handle, &account, "Dinner", "2026-11-24", -1240);
    let form = open(&handle, &format!("money/txn/{txn}/edit"), false);
    let changed = first(change_moment(
        &handle,
        form.instance,
        "field/date",
        "2026-11-19",
    ));
    assert!(text(&changed).contains("2026-11-19"));
    assert!(!text(&changed).contains("save_disabled"));
    change_flag(&handle, form.instance, "field/more", true);
    let changed = first(change_moment(
        &handle,
        form.instance,
        "field/value_date",
        "2026-11-20",
    ));
    assert!(text(&changed).contains("2026-11-20"));
    tap(&handle, form.instance, "form/save");
    let held = reader(&handle)
        .run(&reads::TXN_BY_ID, &Args::new().text("id", &txn))
        .expect("payment")
        .rows;
    assert_eq!(held[0].posted_on, "2026-11-19");
    assert_eq!(held[0].value_date.as_deref(), Some("2026-11-20"));

    let checkpoint = open(
        &handle,
        &format!("money/account/{account}/checkpoint"),
        false,
    );
    change_text(&handle, checkpoint.instance, "field/balance", "150");
    let changed = first(change_moment(
        &handle,
        checkpoint.instance,
        "field/day",
        "2026-11-22",
    ));
    assert!(text(&changed).contains("2026-11-22"));
    tap(&handle, checkpoint.instance, "form/save");
    let held = reader(&handle)
        .run(&reads::CHECKPOINTS, &Args::new().text("account", &account))
        .expect("balance")
        .rows;
    assert_eq!(held[0].day, "2026-11-22");
}
