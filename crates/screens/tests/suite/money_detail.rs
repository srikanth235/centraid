use serde_json::json;

use centraid_domain::apps::money as reads;
use centraid_domain::read::Args;

use super::room_support::{change_text, command, first, open, phone, reader, status_of, tap, text};

fn seeded_transaction(handle: &centraid_core::Handle) -> String {
    let account = command(
        handle,
        "account.add",
        json!({ "title": "Checking", "type": "checking", "currency": "USD" }),
        "add-account",
    )["id"]
        .as_str()
        .expect("new account id")
        .to_owned();
    command(
        handle,
        "txn.add",
        json!({ "account_id": account, "posted_on": "2026-11-24", "amount": "84.50", "flow": "out", "title": "Market Fresh" }),
        "add-txn",
    )["id"]
        .as_str()
        .expect("new transaction id")
        .to_owned()
}

fn lines_under<'a>(rendered: &'a str, header: &str) -> Vec<&'a str> {
    rendered
        .lines()
        .skip_while(|line| line.trim() != header)
        .skip(1)
        .take_while(|line| line.starts_with("    "))
        .collect()
}

#[test]
fn a_cleared_memo_stays_empty_after_reopening_and_undo_recovers_the_previous_memo() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "money-clear-memo");
    let id = seeded_transaction(&handle);
    let memo = || {
        reader(&handle)
            .run(&reads::TXN_BY_ID, &Args::new().text("id", &id))
            .expect("payment")
            .rows
            .remove(0)
            .memo
    };
    let detail = || open(&handle, &format!("money/txn/{id}"), false);
    let edit = |key: &str, value: &str| {
        let form = first(tap(&handle, detail().instance, "key/edit"));
        change_text(&handle, form.instance, key, value);
        first(tap(&handle, form.instance, "form/save"))
    };
    command(
        &handle,
        "txn.edit",
        json!({"id":id,"memo":" Original "}),
        "memo",
    );
    edit("field/title", "Corner shop");
    assert_eq!(memo().as_deref(), Some(" Original "));
    edit("field/memo", "Replacement");
    assert_eq!(memo().as_deref(), Some("Replacement"));
    let cleared = edit("field/memo", "");
    assert_eq!(memo(), None);
    let undo = &status_of(&cleared).expect("undo").action_selector_id;
    tap(&handle, cleared.instance, undo);
    assert_eq!(memo().as_deref(), Some("Replacement"));
    edit("field/memo", "   ");
    assert_eq!(memo(), None);
    assert!(!text(&detail()).contains("Replacement"));
}

#[test]
fn a_transaction_wears_more_and_edit_with_its_verbs_inside() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "money-detail-bar");
    let id = seeded_transaction(&handle);
    let shown = open(&handle, &format!("money/txn/{id}"), false);
    let rendered = text(&shown);

    let keys: Vec<String> = shown
        .room
        .as_ref()
        .and_then(|room| room.header.as_ref())
        .expect("header")
        .keys
        .iter()
        .map(|key| key.selector_id.clone())
        .collect();
    assert_eq!(keys, ["key/menu", "key/edit"], "{rendered}");
    assert!(!rendered.contains("action_bar"), "{rendered}");

    let menu: Vec<&str> = rendered
        .lines()
        .filter_map(|line| line.split(" #menu/").nth(1))
        .filter_map(|id| id.split_whitespace().next())
        .collect();
    assert_eq!(
        menu,
        [
            "share", "star", "tag", "link-to", "transfer", "versions", "trash"
        ],
        "{rendered}"
    );
}

#[test]
fn a_new_transaction_opens_on_the_amount_and_an_edit_does_not() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "money-amount-focus");
    let id = seeded_transaction(&handle);

    let new = text(&open(&handle, "money/new", false));
    let amount = new
        .lines()
        .find(|line| line.contains("#field/amount"))
        .unwrap_or_else(|| panic!("no amount field:\n{new}"));
    assert!(amount.contains("focused"), "{amount}");

    let edit = text(&open(&handle, &format!("money/txn/{id}/edit"), false));
    let amount = edit
        .lines()
        .find(|line| line.contains("#field/amount"))
        .unwrap_or_else(|| panic!("no amount field:\n{edit}"));
    assert!(!amount.contains("focused"), "{amount}");
}

#[test]
fn activity_offers_selection_and_filters_beside_add_and_keeps_row_selection() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "money-select");
    let txn = seeded_transaction(&handle);
    let activity = open(&handle, "money", true);
    let rendered = text(&activity);
    let header = activity
        .room
        .as_ref()
        .and_then(|room| room.header.as_ref())
        .expect("activity header");
    assert!(header.filter.is_some(), "{rendered}");
    assert_eq!(header.keys.len(), 1, "{rendered}");
    assert_eq!(header.keys[0].selector_id, "key/add");
    let menu = header
        .filter
        .as_ref()
        .and_then(|f| f.menu.as_ref())
        .expect("selection and filter menu");
    let items: Vec<_> = menu
        .sections
        .iter()
        .flat_map(|section| &section.items)
        .map(|item| item.selector_id.as_str())
        .collect();
    assert_eq!(items, ["filter/select", "filter/open"]);
    for old in ["#menu/select", "#key/menu"] {
        assert!(!rendered.contains(old), "{rendered}");
    }
    assert!(rendered.contains("show=\"Show 1\""), "{rendered}");
    assert!(
        rendered.contains(&format!("#row/{txn}/menu/select")),
        "{rendered}"
    );
    let selecting = text(&first(tap(&handle, activity.instance, "filter/select")));
    assert!(selecting.contains("#selection/categorize"), "{selecting}");
    for one_name in ["Uncategorized", "Need a category"] {
        assert!(!rendered.contains(one_name), "{rendered}");
    }
}

#[test]
fn rules_are_listed_with_the_deciding_rule_first_and_counted_from_one() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "money-rule-order");
    let category = |title: &str| {
        command(&handle, "category.add", json!({ "title": title }), title)["id"]
            .as_str()
            .expect("a category")
            .to_owned()
    };
    let (apples, books) = (category("Apples"), category("Books"));
    let rule = |mode: &str, words: &str, category: &str| {
        command(
            &handle,
            "rule.add",
            json!({ "match_mode": mode, "match_text": words, "category_id": category }),
            words,
        )["id"]
            .as_str()
            .expect("a rule")
            .to_owned()
    };
    rule("is", "EXACT", &apples);
    let books_rule = rule("contains", "FIRST", &books);
    rule("contains", "SECOND", &apples);
    let listed = |drawn: &str| {
        let mut words =
            ["EXACT", "FIRST", "SECOND"].map(|word| (drawn.find(word).expect("listed"), word));
        words.sort_unstable();
        words.map(|(_, word)| word)
    };
    let drawn = text(&open(&handle, "money/rules", false));
    assert_eq!(listed(&drawn), ["EXACT", "FIRST", "SECOND"], "{drawn}");

    let form = open(&handle, &format!("money/rule/{books_rule}/edit"), false);
    assert!(text(&form).contains("2 · Earlier rules"), "{}", text(&form));
    let moved = text(&first(tap(&handle, form.instance, "rule/position-down")));
    assert!(moved.contains("3 · Earlier rules"), "{moved}");
    tap(&handle, form.instance, "form/save");
    let drawn = text(&open(&handle, "money/rules", false));
    assert_eq!(listed(&drawn), ["EXACT", "SECOND", "FIRST"], "{drawn}");

    let form = open(&handle, &format!("money/rule/{books_rule}/edit"), false);
    let gone = tap(&handle, form.instance, "rule/delete");
    assert!(format!("{gone:?}").contains("Rule deleted"), "{gone:?}");
    let drawn = text(&open(&handle, "money/rules", false));
    assert!(!drawn.contains("FIRST"), "{drawn}");
}

#[test]
fn spending_and_cash_flow_add_and_cash_flow_follows_the_account_and_month() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "money-headers");
    let account = |title: &str| {
        command(
            &handle,
            "account.add",
            json!({ "title": title, "type": "checking", "currency": "USD" }),
            title,
        )["id"]
            .as_str()
            .expect("an account")
            .to_owned()
    };
    let (cash, bank) = (account("Cash"), account("Bank"));
    for (key, account, day, amount) in [
        ("a", &cash, "2026-11-10", -1100),
        ("b", &bank, "2026-11-11", -2200),
        ("c", &cash, "2026-10-12", -3300),
    ] {
        command(
            &handle,
            "txn.add",
            json!({ "account_id": account, "posted_on": day, "amount": centraid_vault::commands::money::magnitude(amount, "USD"), "flow": centraid_vault::commands::money::flow(amount)}),
            key,
        );
    }
    let spending = text(&open(&handle, "money/spending", true));
    assert!(spending.contains("#key/add"), "{spending}");

    let shown = open(&handle, "money/cashflow", true);
    let drawn = text(&shown);
    for wanted in ["#key/add", "#month", "#filter/account/all", "Net · -$33.00"] {
        assert!(drawn.contains(wanted), "{wanted}: {drawn}");
    }
    let one = text(&first(tap(
        &handle,
        shown.instance,
        &format!("filter/account/{cash}"),
    )));
    assert!(
        one.contains("Net · -$11.00") && !one.contains("$22.00"),
        "{one}"
    );
    let october = text(&first(super::room_support::change_option(
        &handle,
        shown.instance,
        "month",
        "2026-10",
    )));
    assert!(
        october.contains("Net · -$33.00") && !october.contains("$11.00"),
        "{october}"
    );
}

#[test]
fn categorize_asks_first_and_files_the_whole_selection_with_one_undo() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "money-categorize");
    let first_txn = seeded_transaction(&handle);
    let account = reader(&handle)
        .run(&reads::TXN_BY_ID, &Args::new().text("id", &first_txn))
        .expect("the transaction")
        .rows[0]
        .account_id
        .clone();
    let second_txn = command(
        &handle,
        "txn.add",
        json!({ "account_id": account, "posted_on": "2026-11-23", "amount": "3.00", "flow": "out", "title": "Coffee" }),
        "coffee",
    )["id"]
        .as_str()
        .expect("a transaction")
        .to_owned();
    let category = |title: &str| {
        command(&handle, "category.add", json!({ "title": title }), title)["id"]
            .as_str()
            .expect("a category")
            .to_owned()
    };
    category("Clothes");
    let records = category("Records");
    let filed = |txn: &str| {
        reader(&handle)
            .run(&reads::TXN_SPLITS, &Args::new().text("txn", txn))
            .expect("splits")
            .rows
            .into_iter()
            .map(|row| row.category_id)
            .collect::<Vec<_>>()
    };

    let list = open(&handle, "money", true).instance;
    let selected = text(&first(tap(
        &handle,
        list,
        &format!("row/{first_txn}/menu/select"),
    )));
    assert!(selected.contains("1 selected"), "{selected}");
    let selecting = text(&first(tap(&handle, list, &format!("row/{first_txn}"))));
    let key = selecting
        .lines()
        .find(|line| line.contains("#selection/categorize"))
        .unwrap_or_else(|| panic!("no Categorize:\n{selecting}"));
    assert!(key.contains("disabled"), "{key}");
    for txn in [&first_txn, &second_txn] {
        tap(&handle, list, &format!("row/{txn}"));
    }
    let sheet = first(tap(&handle, list, "selection/categorize"));
    assert!(
        filed(&first_txn).is_empty() && filed(&second_txn).is_empty(),
        "nothing is written before a choice"
    );
    let back = first(tap(&handle, sheet.instance, &format!("pick/{records}")));
    assert_eq!(filed(&first_txn), std::slice::from_ref(&records));
    assert_eq!(filed(&second_txn), [records]);
    let said = status_of(&back).expect("it says what it did");
    assert_eq!(said.sentence, "Filed under Records");
    let undo = said.action_selector_id.clone();
    assert!(
        !text(&back).contains("selection/categorize"),
        "{}",
        text(&back)
    );
    tap(&handle, back.instance, &undo);
    assert!(filed(&first_txn).is_empty() && filed(&second_txn).is_empty());
}
