use centraid_assist::native::{Flags, park::Writes};
use centraid_domain::read::{Args, Reader};
use centraid_nativetools::vaultio::{Handle, SetClock, open_session};
use serde_json::json;

const NOW: &str = "2026-11-28T10:30:02";

#[test]
fn parked_category_and_budget_edits_match_typed_vault_reads() {
    let dir = tempfile::tempdir().expect("temporary vault directory");
    let path = dir.path().join("vault.db");
    let setup = Handle::create(
        &path,
        SetClock::at(1_795_687_200_000),
        "park-money-fixture",
        "Sam Park",
    )
    .expect("scratch vault founds");
    let account_id = "019a1111-1111-7111-8111-aaaaaaaaaaaa";
    let category_id = "019a1111-1111-7111-8111-bbbbbbbbbbbb";
    for (command, input) in [
        (
            "account.add",
            json!({"id":account_id,"title":"Daily","type":"checking","currency":"USD"}),
        ),
        (
            "category.add",
            json!({"id":category_id,"title":"Shadow Budget Food"}),
        ),
        (
            "budget.set",
            json!({"category_id":category_id,"month":"2026-11","amount_minor":12000,"carry":false}),
        ),
    ] {
        let result = setup.run(command, input).expect("setup command executes");
        assert!(result.ok, "{command}: {result:?}");
    }
    drop(setup);

    let mut session = open_session(
        &path,
        NOW.parse().expect("clock parses"),
        "Sam Park",
        Flags {
            writes: Writes::Shadow,
            ..Flags::default()
        },
    )
    .expect("shadow session opens");

    let found = session.call(
        "find",
        &json!({"kind":"budget","text":"Shadow Budget Food 2026-11"}),
    );
    assert!(
        found["text"]
            .as_str()
            .is_some_and(|text| text.contains("Shadow Budget Food 2026-11")),
        "{found}"
    );
    let amount = session.call("edit", &json!({"rows":"@1","args":{"amount":"125.00"}}));
    assert!(
        amount["effect"].get("error").is_none(),
        "budget amount edit should run: {amount}"
    );
    let next_turn = session.user("Set the budget carry forward.");
    assert!(
        !next_turn["ends_turn"].as_bool().unwrap_or(false),
        "{next_turn}"
    );
    let carry = session.call("edit", &json!({"rows":"@1","args":{"carry":"yes"}}));
    assert!(
        carry["effect"].get("error").is_none(),
        "budget carry edit should run: {carry}"
    );
    let drift = session.take_drift();
    assert!(
        drift.is_empty(),
        "Money patch must match real World: {drift:#?}"
    );

    let budgets = Reader::open(&path)
        .expect("reader opens")
        .run(
            &centraid_domain::apps::money::BUDGETS_FOR_MONTH,
            &Args::new().text("month", "2026-11"),
        )
        .expect("typed budget read succeeds")
        .rows;
    let budget = budgets
        .iter()
        .find(|row| row.category_id == category_id)
        .expect("edited budget exists");
    assert_eq!(budget.amount_minor, 12500);
    assert!(budget.carry);
}

#[test]
fn parked_category_creation_matches_typed_vault_read() {
    let dir = tempfile::tempdir().expect("temporary vault directory");
    let path = dir.path().join("vault.db");
    let setup = Handle::create(
        &path,
        SetClock::at(1_795_687_200_000),
        "park-money-category-fixture",
        "Sam Park",
    )
    .expect("scratch vault founds");
    drop(setup);

    let mut session = open_session(
        &path,
        NOW.parse().expect("clock parses"),
        "Sam Park",
        Flags {
            writes: Writes::Shadow,
            ..Flags::default()
        },
    )
    .expect("shadow session opens");
    let created = session.call(
        "create",
        &json!({"kind":"category","args":{"name":"Coffee Shops"}}),
    );
    assert!(
        created["text"]
            .as_str()
            .is_some_and(|text| text.starts_with("created:")),
        "{created}"
    );
    let drift = session.take_drift();
    assert!(
        drift.is_empty(),
        "category creation patch diverged: {drift:#?}"
    );
    let id = created["effect"]["diff"]["rows"]
        .as_array()
        .and_then(|rows| {
            rows.iter().find_map(|row| {
                (row["kind"] == "category" && row["change"] == "created")
                    .then(|| row["id"].as_str())
                    .flatten()
            })
        })
        .expect("created category id is in diff");
    let categories = Reader::open(&path)
        .expect("reader opens")
        .run(&centraid_domain::apps::money::CATEGORIES, &Args::new())
        .expect("typed category read succeeds")
        .rows;
    assert!(
        categories
            .iter()
            .any(|row| row.id == id && row.title == "Coffee Shops"),
        "{categories:?}"
    );
}

#[test]
fn parked_account_opening_and_clear_match_typed_vault_read() {
    let dir = tempfile::tempdir().expect("temporary vault directory");
    let path = dir.path().join("vault.db");
    let setup = Handle::create(
        &path,
        SetClock::at(1_795_687_200_000),
        "park-money-opening-fixture",
        "Sam Park",
    )
    .expect("scratch vault founds");
    let account_id = "019a1111-1111-7111-8111-cccccccccccc";
    let created = setup
        .run(
            "account.add",
            json!({"id":account_id,"title":"Opening Account","type":"checking","currency":"USD"}),
        )
        .expect("account.add executes");
    assert!(created.ok, "{created:?}");
    drop(setup);

    let mut session = open_session(
        &path,
        NOW.parse().expect("clock parses"),
        "Sam Park",
        Flags {
            writes: Writes::Shadow,
            ..Flags::default()
        },
    )
    .expect("shadow session opens");
    let found = session.call("find", &json!({"kind":"account","text":"Opening Account"}));
    assert!(
        found["text"]
            .as_str()
            .is_some_and(|text| text.contains("Opening Account")),
        "{found}"
    );
    let set = session.call(
        "edit",
        &json!({"rows":"@1","args":{"opening":"450.00","opening_on":"2026-11-01"}}),
    );
    assert!(
        set["effect"].get("error").is_none(),
        "opening edit should run: {set}"
    );
    let next = session.user("Clear the opening balance.");
    assert!(!next["ends_turn"].as_bool().unwrap_or(false), "{next}");
    let clear = session.call("edit", &json!({"rows":"@1","args":{"opening":"0"}}));
    assert!(
        clear["effect"].get("error").is_none(),
        "opening clear should run: {clear}"
    );
    let drift = session.take_drift();
    assert!(
        drift.is_empty(),
        "account opening patch must match World: {drift:#?}"
    );

    let account = Reader::open(&path)
        .expect("reader opens")
        .run(
            &centraid_domain::apps::money::ACCOUNT_BY_ID,
            &Args::new().text("id", account_id),
        )
        .expect("typed account detail read succeeds")
        .rows
        .into_iter()
        .next()
        .expect("account remains live");
    assert_eq!(account.opening_minor, 0);
    assert_eq!(
        account.opening_on, None,
        "omitted opening_on clears its prior date"
    );
}

#[test]
fn parked_transaction_add_and_categorize_match_typed_vault_reads() {
    let dir = tempfile::tempdir().expect("temporary vault directory");
    let path = dir.path().join("vault.db");
    let setup = Handle::create(
        &path,
        SetClock::at(1_795_687_200_000),
        "park-money-transaction-fixture",
        "Sam Park",
    )
    .expect("scratch vault founds");
    let account_id = "019a1111-1111-7111-8111-dddddddddddd";
    let category_id = "019a1111-1111-7111-8111-eeeeeeeeeeee";
    for (command, input) in [
        (
            "account.add",
            json!({"id":account_id,"title":"Shadow Daily","type":"checking","currency":"USD"}),
        ),
        (
            "category.add",
            json!({"id":category_id,"title":"Shadow Dinner"}),
        ),
    ] {
        let result = setup.run(command, input).expect("setup command executes");
        assert!(result.ok, "{command}: {result:?}");
    }
    drop(setup);

    let mut session = open_session(
        &path,
        NOW.parse().expect("clock parses"),
        "Sam Park",
        Flags {
            writes: Writes::Shadow,
            ..Flags::default()
        },
    )
    .expect("shadow session opens");
    let created = session.call(
        "create",
        &json!({
            "kind":"transaction",
            "args":{"name":"Dinner","account":"Shadow Daily","amount":"12.50"}
        }),
    );
    assert!(
        created["text"]
            .as_str()
            .is_some_and(|text| text.starts_with("created:")),
        "{created}"
    );
    let created_drift = session.take_drift();
    assert!(
        created_drift.is_empty(),
        "transaction create patch diverged: {created_drift:#?}"
    );
    let txn_id = created["effect"]["diff"]["rows"]
        .as_array()
        .and_then(|rows| {
            rows.iter().find_map(|row| {
                (row["kind"] == "transaction" && row["change"] == "created")
                    .then(|| row["id"].as_str())
                    .flatten()
            })
        })
        .expect("created transaction id is in the diff");

    let next = session.user("File that transaction under another category.");
    assert!(!next["ends_turn"].as_bool().unwrap_or(false), "{next}");
    let found = session.call("find", &json!({"kind":"transaction","text":"Dinner"}));
    assert!(
        found["text"]
            .as_str()
            .is_some_and(|text| text.contains("Dinner")),
        "{found}"
    );
    let categorized = session.call(
        "do",
        &json!({"verb":"categorize","rows":"@1","args":{"category":"Shadow Dinner"}}),
    );
    assert!(
        categorized["effect"].get("error").is_none(),
        "categorize should run: {categorized}"
    );
    let categorized_drift = session.take_drift();
    assert!(
        categorized_drift.is_empty(),
        "categorization patch diverged: {categorized_drift:#?}"
    );

    let next = session.user("Change the transaction amount to 14.50.");
    assert!(!next["ends_turn"].as_bool().unwrap_or(false), "{next}");
    let edited = session.call("edit", &json!({"rows":"@1","args":{"amount":"14.50"}}));
    assert!(
        edited["effect"].get("error").is_none(),
        "transaction amount edit should run: {edited}"
    );
    let edited_drift = session.take_drift();
    assert!(
        edited_drift.is_empty(),
        "transaction edit patch diverged: {edited_drift:#?}"
    );

    let reader = Reader::open(&path).expect("reader opens");
    let txns = reader
        .run(
            &centraid_domain::apps::money::TXN_BY_ACCOUNT,
            &Args::new().text("account", account_id),
        )
        .expect("typed account transaction read succeeds")
        .rows;
    let txn = txns
        .iter()
        .find(|row| row.id == txn_id)
        .expect("created transaction is readable");
    assert_eq!(txn.amount_minor, 1450);
    assert_eq!(txn.status, "posted");
    let categorized_rows = reader
        .run(
            &centraid_domain::apps::money::TXN_BY_CATEGORY,
            &Args::new().text("category", category_id),
        )
        .expect("typed category transaction read succeeds")
        .rows;
    assert!(
        categorized_rows.iter().any(|row| row.id == txn_id),
        "categorized transaction is missing: {categorized_rows:?}"
    );
    let detail = reader
        .run(
            &centraid_domain::apps::money::TXN_BY_ID,
            &Args::new().text("id", txn_id),
        )
        .expect("typed transaction detail read succeeds")
        .rows;
    let detail = detail.first().expect("created transaction detail exists");
    assert_eq!(detail.title, "Dinner");
    assert_eq!(detail.amount_minor, 1450);
    assert_eq!(detail.status, "posted");
}

#[test]
fn parked_rule_create_and_edit_match_typed_vault_reads() {
    let dir = tempfile::tempdir().expect("temporary vault directory");
    let path = dir.path().join("vault.db");
    let setup = Handle::create(
        &path,
        SetClock::at(1_795_687_200_000),
        "park-money-rule-fixture",
        "Sam Park",
    )
    .expect("scratch vault founds");
    let category_id = "019a1111-1111-7111-8111-ffffffffffff";
    let category = setup
        .run("category.add", json!({"id":category_id,"title":"Coffee"}))
        .expect("category.add executes");
    assert!(category.ok, "{category:?}");
    let other_category_id = "019a1111-1111-7111-8111-131313131313";
    let other_category = setup
        .run(
            "category.add",
            json!({"id":other_category_id,"title":"Tea"}),
        )
        .expect("second category.add executes");
    assert!(other_category.ok, "{other_category:?}");
    drop(setup);

    let mut session = open_session(
        &path,
        NOW.parse().expect("clock parses"),
        "Sam Park",
        Flags {
            writes: Writes::Shadow,
            ..Flags::default()
        },
    )
    .expect("shadow session opens");
    let created = session.call(
        "create",
        &json!({"kind":"rule","args":{"name":"blue bottle","category":"Coffee","match":"contains"}}),
    );
    assert!(
        created["text"]
            .as_str()
            .is_some_and(|text| text.starts_with("created:")),
        "{created}"
    );
    let add_drift = session.take_drift();
    assert!(add_drift.is_empty(), "rule add drift: {add_drift:#?}");
    let rule_id = created["effect"]["diff"]["rows"]
        .as_array()
        .and_then(|rows| {
            rows.iter().find_map(|row| {
                (row["kind"] == "rule" && row["change"] == "created")
                    .then(|| row["id"].as_str())
                    .flatten()
            })
        })
        .expect("created rule id is in diff");

    let next = session.user("Move the rule to Tea and set its position to 2.5.");
    assert!(!next["ends_turn"].as_bool().unwrap_or(false), "{next}");
    let found = session.call("find", &json!({"kind":"rule","text":"blue bottle"}));
    assert!(
        found["text"]
            .as_str()
            .is_some_and(|text| text.contains("blue bottle")),
        "{found}"
    );
    let edited = session.call(
        "edit",
        &json!({"rows":"@1","args":{"category":"Tea","position":"2.5"}}),
    );
    assert!(
        edited["effect"].get("error").is_none(),
        "rule edit should run: {edited}"
    );
    let edit_drift = session.take_drift();
    assert!(edit_drift.is_empty(), "rule edit drift: {edit_drift:#?}");
    let next = session.user("Add up that rule's position.");
    assert!(!next["ends_turn"].as_bool().unwrap_or(false), "{next}");
    let found = session.call("find", &json!({"kind":"rule","text":"blue bottle"}));
    assert!(
        found["text"]
            .as_str()
            .is_some_and(|text| text.contains("blue bottle")),
        "{found}"
    );
    let position_sum = session.call(
        "compute",
        &json!({"op":"sum","field":"position","rows":"@1"}),
    );
    assert!(
        position_sum["text"]
            .as_str()
            .is_some_and(|text| text.contains("2.5")),
        "the Session must retain a fractional rule position through aggregation: {position_sum}"
    );

    let rules = Reader::open(&path)
        .expect("reader opens")
        .run(
            &centraid_domain::apps::money::RULES_BY_CATEGORY,
            &Args::new().text("category", other_category_id),
        )
        .expect("typed rule read succeeds")
        .rows;
    let rule = rules
        .iter()
        .find(|rule| rule.id == rule_id)
        .expect("rule remains in category");
    let pattern: serde_json::Value =
        serde_json::from_str(&rule.pattern).expect("stored pattern is valid JSON");
    assert_eq!(pattern["match"], "contains");
    assert_eq!(
        rule.position, 2.5,
        "fractional position survives typed readback"
    );
    assert_eq!(pattern["text"], "blue bottle");
    assert_eq!(rule.category_title, "Tea");
    assert_eq!(rule.position, 2.5);

    let next = session.user("Delete that rule.");
    assert!(!next["ends_turn"].as_bool().unwrap_or(false), "{next}");
    let deleted = session.call("do", &json!({"verb":"delete","rows":"@1"}));
    assert!(
        deleted["effect"].get("error").is_none(),
        "rule delete should run: {deleted}"
    );
    let delete_drift = session.take_drift();
    assert!(
        delete_drift.is_empty(),
        "rule delete drift: {delete_drift:#?}"
    );
    let rules = Reader::open(&path)
        .expect("reader opens")
        .run(
            &centraid_domain::apps::money::RULES_BY_CATEGORY,
            &Args::new().text("category", other_category_id),
        )
        .expect("typed rule read after deletion succeeds")
        .rows;
    assert!(!rules.iter().any(|rule| rule.id == rule_id));

    let next = session.user("Undo the rule deletion.");
    assert!(!next["ends_turn"].as_bool().unwrap_or(false), "{next}");
    let undone = session.call("do", &json!({"verb":"undo"}));
    assert!(
        undone["effect"].get("error").is_none(),
        "rule delete Undo should run: {undone}"
    );
    let undo_drift = session.take_drift();
    assert!(undo_drift.is_empty(), "rule Undo drift: {undo_drift:#?}");
    let rules = Reader::open(&path)
        .expect("reader opens")
        .run(
            &centraid_domain::apps::money::RULES_BY_CATEGORY,
            &Args::new().text("category", other_category_id),
        )
        .expect("typed rule read after Undo succeeds")
        .rows;
    let restored = rules
        .iter()
        .find(|rule| rule.id == rule_id)
        .expect("Undo restores the deleted rule");
    assert_eq!(restored.position, 2.5);
}

#[test]
fn parked_transaction_create_uses_the_selected_accounts_currency_precision() {
    let dir = tempfile::tempdir().expect("temporary vault directory");
    let path = dir.path().join("vault.db");
    let setup = Handle::create(
        &path,
        SetClock::at(1_795_687_200_000),
        "park-money-jpy-fixture",
        "Sam Park",
    )
    .expect("scratch vault founds");
    let account_id = "019a1111-1111-7111-8111-121212121212";
    let account = setup
        .run(
            "account.add",
            json!({"id":account_id,"title":"Yen Cash","type":"cash","currency":"JPY"}),
        )
        .expect("account.add executes");
    assert!(account.ok, "{account:?}");
    drop(setup);

    let mut session = open_session(
        &path,
        NOW.parse().expect("clock parses"),
        "Sam Park",
        Flags {
            writes: Writes::Shadow,
            ..Flags::default()
        },
    )
    .expect("shadow session opens");
    let created = session.call(
        "create",
        &json!({"kind":"transaction","args":{"name":"Tea","account":"Yen Cash","amount":"100"}}),
    );
    assert!(
        created["text"]
            .as_str()
            .is_some_and(|text| text.starts_with("created:")),
        "{created}"
    );
    let drift = session.take_drift();
    assert!(drift.is_empty(), "JPY transaction create drift: {drift:#?}");
    let id = created["effect"]["diff"]["rows"]
        .as_array()
        .and_then(|rows| {
            rows.iter().find_map(|row| {
                (row["kind"] == "transaction" && row["change"] == "created")
                    .then(|| row["id"].as_str())
                    .flatten()
            })
        })
        .expect("created transaction id is in diff");
    let row = Reader::open(&path)
        .expect("reader opens")
        .run(
            &centraid_domain::apps::money::TXN_BY_ID,
            &Args::new().text("id", id),
        )
        .expect("typed transaction detail read succeeds")
        .rows
        .into_iter()
        .next()
        .expect("new transaction is readable");
    assert_eq!(row.amount_minor, 100);
}
