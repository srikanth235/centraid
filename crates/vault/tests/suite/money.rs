//! Money against the v0 tables (#1214): accounts and their balances, a line entered by hand or
//! stated by a bank, the proposed match between the two, a line's categories in `txn_split` and the
//! one rule that they add up, transfers across currencies, categories, budgets and rules, and what
//! a month reads. The rules the database holds for these tables are also written as raw SQL in
//! `schema_rules.rs`; the spreadsheet door is `txn_portable.rs`.

use crate::common;

use centraid_vault::commands::follow;
use centraid_vault::commands::money::{self, Spent};
use centraid_vault::commands::txn;
use centraid_vault::{Command, Principal};
use common::world::World;
use serde_json::{Value, json};

fn world(seed: &str) -> World {
    World::new(seed)
}

fn account(w: &World, title: &str) -> String {
    w.ok(
        "account.add",
        json!({ "title": title, "type": "checking", "currency": "USD" }),
    )["id"]
        .as_str()
        .expect("an id")
        .to_owned()
}

fn account_in(w: &World, title: &str, kind: &str, currency: &str) -> String {
    w.ok(
        "account.add",
        json!({ "title": title, "type": kind, "currency": currency }),
    )["id"]
        .as_str()
        .expect("an id")
        .to_owned()
}

#[test]
fn opening_debt_carries_its_day_and_a_guarded_correction_can_be_undone() {
    let w = world("opening_debt");
    for kind in ["credit_card", "loan"] {
        let id = w.ok(
            "account.add",
            json!({"title":kind,"type":kind,"currency":"USD",
            "opening_owed":true,"opening": "120.00","opening_on":"2026-01-31"}),
        )["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let balance = || read(&w, |db| money::balance_on(db, &id, "2026-02-10"));
        assert_eq!(balance(), Some(-12000));
        hand(&w, &id, "2026-01-31", -999, "Already counted");
        hand(&w, &id, "2026-02-01", 250, "Paid");
        assert_eq!(balance(), Some(-11750));
        let input = json!({"id":id,"opening": "200.00","opening_owed":true,"opening_on":"2026-01-31","expected_rev":0});
        let updated = w.ok("account.edit", input.clone());
        assert_eq!(updated["rev"], 1);
        assert_eq!(balance(), Some(-19750));
        assert!(!w.refused("account.edit", input).is_empty());
        let seq = w.one::<i64>("SELECT MAX(seq) FROM revision WHERE entity_id=?1", &[&id]);
        w.ok("history.restore_version", json!({"id":id,"seq":seq}));
        assert_eq!(balance(), Some(-11750));
    }
}

#[test]
fn an_account_edit_validates_and_undoes_the_name_type_and_opening_as_one_change() {
    let w = world("combined_opening");
    let id = account(&w, "Cash");
    let title = || w.one::<String>("SELECT title FROM entity WHERE id = ?1", &[&id]);
    let balance = || read(&w, |db| money::balance_on(db, &id, "2026-02-28"));
    for fields in [
        json!({"opening_on":"2026-01-01"}),
        json!({"opening_owed":false}),
        json!({"opening": "0.01","opening_on":"2026-02-30"}),
        json!({"opening": "0.01","opening_on":"2026-01-01","opening_owed":true}),
    ] {
        let mut input = fields;
        input["id"] = json!(id);
        input["title"] = json!("Refused");
        assert!(!w.refused("account.edit", input).is_empty());
        assert_eq!(title(), "Cash");
    }

    let mut edit = json!({
        "id":id, "expected_rev":0, "title":"Visa", "type":"credit_card",
        "opening": "8.00", "opening_owed":true, "opening_on":"2026-01-01"
    });
    let done = w.ok("account.edit", edit.clone());
    assert_eq!(done["rev"], 1);
    assert_eq!(
        done["replaced"],
        json!({
            "title":"Cash", "type":"checking", "opening": "0.00", "opening_on":null
        })
    );
    assert_eq!(title(), "Visa");
    assert_eq!(balance(), Some(-800));

    edit["expected_rev"] = json!(1);
    let same = w.ok("account.edit", edit);
    assert_eq!(same["changed"], false);
    assert_eq!(same["rev"], 1);
    let mut back = done["replaced"].clone();
    back["id"] = json!(id);
    back["expected_rev"] = json!(1);
    assert_eq!(w.ok("account.edit", back)["rev"], 2);
    assert_eq!(title(), "Cash");
    assert_eq!(balance(), Some(0));
    assert_eq!(
        w.one::<Option<String>>("SELECT opening_on FROM account WHERE id = ?1", &[&id]),
        None
    );
}

#[test]
fn undo_of_currency_and_opening_restores_the_original_units_even_when_the_numbers_match() {
    let w = world("opening_units");
    let id = account_in(&w, "Wallet", "cash", "JPY");
    let opening = || w.one::<i64>("SELECT opening_minor FROM account WHERE id=?1", &[&id]);
    let currency = || w.one::<String>("SELECT currency FROM account WHERE id=?1", &[&id]);
    let mut patch = json!({"id":id, "opening": "100", "opening_on":"2026-01-01"});
    w.ok("account.edit", patch.clone());
    patch["currency"] = json!("USD");
    patch["opening"] = json!("1.01");
    assert!(
        w.refused("account.edit", patch.clone())
            .contains("currency")
    );
    assert_eq!(currency(), "JPY");
    patch["opening"] = json!("1.00");
    w.ok("account.edit", patch);
    assert_eq!(currency(), "USD");
    assert_eq!(opening(), 100);
    let seq = w.one::<i64>("SELECT MAX(seq) FROM revision WHERE entity_id=?1", &[&id]);
    w.ok("history.restore_version", json!({"id":id,"seq":seq}));
    assert_eq!(currency(), "JPY");
    assert_eq!(opening(), 100);
}

#[test]
fn zero_on_a_day_and_no_starting_balance_are_distinct() {
    let w = world("zero_opening");
    let id = account(&w, "Savings");
    hand(&w, &id, "2026-02-01", 100, "Before");
    let end = || read(&w, |db| money::balance_on(db, &id, "2026-02-28"));
    assert_eq!(end(), Some(100));
    let dated = json!({"id":id,"opening": "0.00","opening_on":"2026-02-10"});
    w.ok("account.edit", dated.clone());
    assert_eq!(end(), Some(0));
    assert_eq!(w.ok("account.edit", dated)["changed"], false);
    assert!(
        !w.refused(
            "account.edit",
            json!({"id":id,"opening": "0.85","opening_owed":true,"opening_on":"2026-02-10"})
        )
        .is_empty()
    );
    assert!(!w.refused("account.add",json!({"title":"Bad loan","type":"loan","opening": "-0.01","opening_owed":true,"opening_on":"2026-02-10"})).is_empty());
    w.ok(
        "account.edit",
        json!({"id":id,"opening": "0.00","opening_on":null}),
    );
    assert_eq!(end(), Some(100));
}

fn category(w: &World, title: &str, parent_id: Option<&str>) -> String {
    let mut input = json!({ "title": title });
    if let Some(parent_id) = parent_id {
        input["parent_id"] = json!(parent_id);
    }
    w.ok("category.add", input)["id"]
        .as_str()
        .expect("a category id")
        .to_owned()
}

fn rule_current(w: &World, id: &str) -> Value {
    w.vault().read(|db| Ok(db.query_row(
        "SELECT match_mode, match_text, min_minor, max_minor, category_id, display_name, position, account_id, amount_currency FROM rule WHERE id = ?",
        [centraid_vault::id::parse_id_bytes(id)?], |r| Ok(json!({
            "match_mode": r.get::<_,String>(0)?, "match_text": r.get::<_,String>(1)?,
            "min": r.get::<_,Option<i64>>(2)?.map(|v| centraid_vault::commands::money::decimal(v, &r.get::<_, String>(8).unwrap())), "max": r.get::<_,Option<i64>>(3)?.map(|v| centraid_vault::commands::money::decimal(v, &r.get::<_, String>(8).unwrap())),
            "category_id": centraid_vault::id::get_id(r,4)?, "display_name": r.get::<_,Option<String>>(5)?,
            "position": r.get::<_,f64>(6)?, "account_id": centraid_vault::id::get_opt_id(r,7)?
        })))?)).expect("the current rule state")
}

/// A hand line: the id.
fn hand(w: &World, account: &str, day: &str, amount: i64, title: &str) -> String {
    let code = w.one::<String>("SELECT currency FROM account WHERE id=?1", &[account]);
    w.ok(
        "txn.add",
        json!({ "account_id": account, "posted_on": day, "amount": money::magnitude(amount, &code),
                "flow": money::flow(amount), "title": title }),
    )["id"]
        .as_str()
        .expect("an id")
        .to_owned()
}

/// Statement lines `(external id, day, amount, the bank's words)` followed into an account.
fn import(w: &World, account: &str, lines: &[(&str, &str, i64, &str)]) -> Value {
    let code = w.one::<String>("SELECT currency FROM account WHERE id=?1", &[account]);
    let records: Vec<Value> = lines
        .iter()
        .map(|(external, day, amount, words)| {
            json!({
                "external_id": external,
                "fields": {
                    "title": words, "posted_on": day, "amount": money::magnitude(*amount, &code), "flow": money::flow(*amount),
                    "line": { "memo": "m", "imported_from": "csv" },
                }
            })
        })
        .collect();
    w.ok(
        "follow.statement",
        json!({
            "origin": { "ref": account, "label": "Everyday", "fills": account },
            "records": records,
        }),
    )
}

/// The line a statement record became.
fn stated(w: &World, external: &str) -> String {
    w.one(
        "SELECT entity_id FROM source WHERE external_id = ?1",
        &[external],
    )
}

fn read<T>(w: &World, body: impl FnOnce(&rusqlite::Connection) -> centraid_vault::Result<T>) -> T {
    w.vault().read(body).expect("a read")
}

const GROCER: (&str, &str, i64, &str) = ("csv:aaaaa", "2026-03-02", -4_250, "WHOLE FOODS MKT 123");
const PAY: (&str, &str, i64, &str) = ("csv:bbbbb", "2026-03-03", 300_000, "ACME PAYROLL");
const COFFEE: (&str, &str, i64, &str) = ("csv:ccccc", "2026-03-04", -450, "BLUE COFFEE CO");

fn parts(w: &World, id: &str) -> Vec<(String, i64)> {
    read(w, |c| {
        Ok(txn::parts_of(c, id)?
            .into_iter()
            .map(|part| (part.category_id, part.amount_minor))
            .collect())
    })
}

// ---------------------------------------------------------------------------------------------
// 1. Accounts
// ---------------------------------------------------------------------------------------------

#[test]
fn an_account_has_a_type_from_the_lookup_and_an_origin_only_when_a_statement_needs_one() {
    let w = world("account_types");
    // The types are the lookup's rows: a loan, an investment and an asset are accounts too.
    for kind in [
        "checking",
        "savings",
        "credit_card",
        "cash",
        "loan",
        "investment",
        "asset",
    ] {
        account_in(&w, &format!("A {kind}"), kind, "USD");
    }
    assert!(
        w.refused(
            "account.add",
            json!({ "title": "Mortgage", "type": "mortgage" })
        )
        .contains("Choose a type of account.")
    );
    // No bank number and no statement yet: no origin. A number makes the account's one origin.
    let plain = account(&w, "Everyday");
    assert_eq!(
        w.one::<i64>("SELECT COUNT(*) FROM origin WHERE fills = ?1", &[&plain]),
        0
    );
    let numbered = w.ok(
        "account.add",
        json!({ "title": "Card", "type": "credit_card", "external_ref": "1234-5678" }),
    )["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    assert_eq!(
        w.one::<String>("SELECT ref FROM origin WHERE fills = ?1", &[&numbered]),
        "1234-5678"
    );
    // The vault's currency is the default.
    let cash = w.ok("account.add", json!({ "title": "Wallet", "type": "cash" }))["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    assert_eq!(
        w.one::<String>("SELECT currency FROM account WHERE id = ?1", &[&cash]),
        w.one::<String>("SELECT currency FROM vault", &[])
    );
    assert!(
        w.refused(
            "account.add",
            json!({ "title": " everyday ", "type": "savings" })
        )
        .contains("already have an account")
    );
    assert!(
        w.refused(
            "account.add",
            json!({ "title": "Other", "type": "savings", "external_ref": "1234-5678" })
        )
        .contains("bank number")
    );
    // Setting a number makes the origin; clearing it falls back to the account's own id.
    w.ok(
        "account.edit",
        json!({ "id": plain, "external_ref": "99-0001" }),
    );
    assert_eq!(
        w.one::<String>("SELECT ref FROM origin WHERE fills = ?1", &[&plain]),
        "99-0001"
    );
    w.ok("account.edit", json!({ "id": plain, "external_ref": null }));
    assert_eq!(
        w.one::<String>("SELECT ref FROM origin WHERE fills = ?1", &[&plain]),
        plain
    );
    assert_eq!(
        w.refused("account.edit", json!({ "id": plain, "currency": "ZZZ" })),
        "Choose a real currency, like USD."
    );
    // A type is a label: any row of the lookup, and a rename keeps the origin's label in step.
    w.ok(
        "account.edit",
        json!({ "id": numbered, "type": "checking" }),
    );
    w.ok(
        "account.edit",
        json!({ "id": plain, "title": "Rainy day", "type": "savings" }),
    );
    assert_eq!(
        w.one::<String>("SELECT label FROM origin WHERE fills = ?1", &[&plain]),
        "Rainy day"
    );
    assert!(
        w.refused("account.edit", json!({ "id": plain, "type": "nonsense" }))
            .contains("Choose a type of account.")
    );
}

#[test]
fn an_opening_balance_needs_its_day_and_the_currency_may_change_before_the_first_line() {
    let w = world("account_opening");
    assert!(
        w.refused(
            "account.add",
            json!({ "title": "A", "type": "checking", "opening": "5.00"})
        )
        .contains("needs the day")
    );
    let id = w.ok(
        "account.add",
        json!({ "title": "A", "type": "checking", "currency": "USD",
                "opening": "5.00", "opening_on": "2026-01-01" }),
    )["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    assert!(
        w.refused("account.edit", json!({ "id": id, "opening": "0.05"}))
            .contains("needs the day")
    );
    w.ok("account.edit", json!({ "id": id, "opening": "0.00"}));
    w.ok(
        "account.edit",
        json!({ "id": id, "opening": "7.25", "opening_on": "2026-01-02" }),
    );
    w.ok(
        "account.edit",
        json!({ "id": id, "opening": "0.00", "opening_on": null }),
    );
    assert_eq!(
        w.one::<Option<String>>("SELECT opening_on FROM account WHERE id = ?1", &[&id]),
        None,
        "an explicit null clears an opening day"
    );
    w.ok("account.edit", json!({ "id": id, "currency": "eur" }));
    assert_eq!(
        w.one::<String>("SELECT currency FROM account WHERE id = ?1", &[&id]),
        "EUR"
    );
}

#[test]
fn changing_an_accounts_currency_rescales_every_figure_kept_in_it_and_refuses_a_lost_fraction() {
    let w = world("currency_change");
    let id = account_in(&w, "Wallet", "checking", "JPY");
    w.ok(
        "rule.add",
        json!({"match_mode":"contains", "match_text":"dinner","min": "200", "max": "400",
        "account_id":id, "category_id":"category:food.dining"}),
    );
    w.ok(
        "account.edit",
        json!({ "id": id, "opening": "5000", "opening_on": "2026-01-01" }),
    );
    let lunch = hand(&w, &id, "2026-03-01", -1_200, "Lunch");
    let rent = hand(&w, &id, "2026-03-02", -80_000, "Rent");
    w.ok(
        "txn.split",
        json!({ "id": rent, "splits": [
            { "category_id": "category:food.groceries", "amount": "50000", "flow": "out"},
            { "category_id": "category:health.care", "amount": "30000", "flow": "out"} ] }),
    );
    w.ok(
        "checkpoint.add",
        json!({ "account_id": id, "day": "2026-02-01", "balance": "5000"}),
    );
    w.ok(
        "txn.edit",
        json!({ "id": lunch, "original_amount": "0.09", "original_currency": "EUR" }),
    );
    w.ok(
        "budget.set",
        json!({ "month": "2026-03", "category_id": "category:food", "amount": "12.34"}),
    );
    let figures = |w: &World| {
        w.one::<String>(
            "SELECT (SELECT opening_minor FROM account WHERE id = ?1) || ' ' ||
                    (SELECT group_concat(amount_minor, ',') FROM (SELECT amount_minor FROM txn WHERE account_id = ?1 ORDER BY posted_on)) || ' ' ||
                    (SELECT group_concat(amount_minor, ',') FROM (SELECT s.amount_minor FROM txn_split s JOIN txn t ON t.id = s.txn_id WHERE t.account_id = ?1 ORDER BY t.posted_on, s.position)) || ' ' ||
                    (SELECT group_concat(balance_minor, ',') FROM checkpoint WHERE account_id = ?1)",
            &[&id],
        )
    };
    let before = figures(&w);
    assert_eq!(before, "5000 -1200,-80000 -50000,-30000 5000");
    let revisions = w.one::<i64>("SELECT COUNT(*) FROM revision WHERE entity_id = ?1", &[&id]);
    let changed = w.ok("account.edit", json!({ "id": id, "currency": "USD" }));
    assert_eq!(changed["replaced"], json!({ "currency": "JPY" }));
    assert_eq!(w.one::<String>("SELECT amount_currency || ' ' || min_minor || ' ' || max_minor FROM rule WHERE account_id=?1",&[&id]), "USD 20000 40000");
    assert_eq!(
        figures(&w),
        "500000 -120000,-8000000 -5000000,-3000000 500000",
        "yen to dollars: two more places"
    );
    assert_eq!(
        w.one::<String>(
            "SELECT original_amount_minor || original_currency FROM txn WHERE id = ?1",
            &[&lunch]
        ),
        "-9EUR",
        "what was charged in another currency is not this account's"
    );
    assert_eq!(
        w.one::<i64>(
            "SELECT amount_minor FROM budget WHERE category_id = ?1",
            &["category:food"]
        ),
        1_234
    );
    assert_eq!(
        w.one::<i64>("SELECT COUNT(*) FROM revision WHERE entity_id = ?1", &[&id]),
        revisions + 1,
        "one revision"
    );
    // One currency to another with the same minor unit keeps its digits.
    let cad = w.ok("account.edit", json!({ "id": id, "currency": "CAD" }));
    assert_eq!(cad["changed"], true);
    assert_eq!(
        figures(&w),
        "500000 -120000,-8000000 -5000000,-3000000 500000"
    );
    // Back to yen: whole yen, nothing lost, and the digits are what they were.
    w.ok("account.edit", json!({ "id": id, "currency": "JPY" }));
    assert_eq!(
        figures(&w),
        before,
        "taking the change back restores every figure"
    );
    // A split with cents is refused, and nothing moves.
    w.ok("account.edit", json!({ "id": id, "currency": "USD" }));
    w.ok(
        "txn.split",
        json!({ "id": rent, "splits": [
            { "category_id": "category:food.groceries", "amount": "79999.50", "flow": "out"},
            { "category_id": "category:health.care", "amount": "0.50", "flow": "out"} ] }),
    );
    let held = figures(&w);
    assert!(
        w.refused("account.edit", json!({ "id": id, "currency": "JPY" }))
            .contains("has no cents")
    );
    assert_eq!(figures(&w), held);
    assert_eq!(
        w.one::<String>("SELECT currency FROM account WHERE id = ?1", &[&id]),
        "USD"
    );
}

#[test]
fn the_balance_on_a_day_is_derived_at_read_time_and_a_checkpoint_is_a_stated_row() {
    let w = world("balance");
    let id = w.ok(
        "account.add",
        json!({ "title": "A", "type": "checking", "currency": "USD",
                "opening": "50.00", "opening_on": "2026-01-01" }),
    )["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    hand(&w, &id, "2025-12-31", -100, "Before");
    hand(&w, &id, "2026-01-01", -200, "On the day");
    hand(&w, &id, "2026-01-02", -300, "After");
    hand(&w, &id, "2026-02-01", 1_000, "Pay");
    w.ok(
        "txn.add",
        json!({ "account_id": id, "posted_on": "2026-02-02", "amount": "9.99", "flow": "out",
                "title": "Pending", "status": "pending" }),
    );
    let gone = hand(&w, &id, "2026-02-03", -50, "Mistake");
    let on = |day: &str| read(&w, |c| money::balance_on(c, &id, day)).expect("an account");
    // Lines on or before the opening day are already in the opening balance.
    assert_eq!(on("2026-01-01"), 5_000);
    assert_eq!(on("2026-01-02"), 4_700);
    assert_eq!(on("2026-02-28"), 5_700 - 50);
    // Before it opened, the lines between are taken back out.
    assert_eq!(on("2025-12-31"), 5_200);
    // A wrong line is trashed like any item, and the balance is derived again.
    w.ok("entity.trash", json!({ "id": gone }));
    assert_eq!(on("2026-02-28"), 5_700);
    assert!(read(&w, |c| money::balance_on(c, "nobody", "2026-01-01")).is_none());
    // No figure is stored: the account row holds only what it opened with.
    assert_eq!(
        w.one::<i64>("SELECT opening_minor FROM account WHERE id = ?1", &[&id]),
        5_000
    );
    // A checkpoint is what the bank stated, with what the lines say beside it.
    assert!(
        w.refused(
            "checkpoint.add",
            json!({ "account_id": id, "day": "2026-02-30", "balance": "0.01"})
        )
        .contains("real date")
    );
    for (day, stated) in [("2026-01-02", 4_700), ("2026-02-28", 5_000)] {
        w.ok(
            "checkpoint.add",
            json!({ "account_id": id, "day": day, "balance": centraid_vault::commands::money::decimal(stated, "USD")}),
        );
    }
    let gaps = read(&w, |c| money::checkpoint_gaps(c, &id));
    assert_eq!(
        gaps.iter()
            .map(|g| (g.day.as_str(), g.stated_minor, g.derived_minor))
            .collect::<Vec<_>>(),
        [("2026-01-02", 4_700, 4_700), ("2026-02-28", 5_000, 5_700)]
    );
    // Stating a day again is the same row, and the latest word stands.
    assert_eq!(
        w.ok(
            "checkpoint.add",
            json!({ "account_id": id, "day": "2026-02-28", "balance": "50.00"})
        )["written"],
        false
    );
}

#[test]
fn a_layout_is_remembered_on_the_statement_origin_and_forgotten_with_null() {
    let w = world("layout");
    let id = account(&w, "Everyday");
    let layout = json!({
        "header_fingerprint": "date,desc,amt", "delimiter": ",", "date_order": "ymd",
        "sign_mode": "signed", "date_col": 0, "desc_col": 1, "amount_col": 2
    });
    assert!(
        w.refused(
            "account.remember_layout",
            json!({ "id": id, "layout": {
                "header_fingerprint": "x", "delimiter": ",", "date_order": "ymd",
                "sign_mode": "debit_credit", "date_col": 0, "desc_col": 1, "debit_col": 2 } })
        )
        .contains("Choose which column holds the amount.")
    );
    let first = w.ok(
        "account.remember_layout",
        json!({ "id": id, "layout": layout }),
    );
    assert_eq!(first["saved"], true);
    assert_eq!(first["replaced"]["layout"], Value::Null);
    // The origin's config is a JSON object the vault defines: it carries its version.
    assert_eq!(
        w.one::<i64>(
            "SELECT json_extract(config, '$.v') FROM origin WHERE fills = ?1",
            &[&id]
        ),
        1
    );
    assert_eq!(
        w.ok(
            "account.remember_layout",
            json!({ "id": id, "layout": layout })
        )["saved"],
        false
    );
    let forgot = w.ok(
        "account.remember_layout",
        json!({ "id": id, "layout": null }),
    );
    assert_eq!(
        forgot["replaced"]["layout"], layout,
        "the act is taken back by the same layout"
    );
    assert_eq!(
        w.one::<Option<String>>("SELECT config FROM origin WHERE fills = ?1", &[&id]),
        None
    );
}

#[test]
fn trashing_an_account_takes_its_lines_and_restoring_brings_them_back_and_a_purge_takes_all() {
    let w = world("account_trash");
    let id = account(&w, "Everyday");
    import(&w, &id, &[GROCER, PAY]);
    let by_hand = hand(&w, &id, "2026-03-05", -100, "Cash");
    w.ok("entity.trash", json!({ "id": id }));
    assert_eq!(
        w.one::<i64>(
            "SELECT COUNT(*) FROM entity WHERE kind = 'txn' AND deleted_at IS NOT NULL",
            &[]
        ),
        3
    );
    // A line of a trashed account is no line of any month.
    assert!(read(&w, |c| money::spending_in_month(c, "2026-03")).is_empty());
    w.ok("entity.restore", json!({ "id": id }));
    assert_eq!(
        w.one::<i64>(
            "SELECT COUNT(*) FROM entity WHERE kind = 'txn' AND deleted_at IS NOT NULL",
            &[]
        ),
        0
    );
    w.ok("entity.trash", json!({ "id": by_hand }));
    w.ok("entity.trash", json!({ "id": id }));
    w.ok("entity.purge", json!({ "id": id }));
    for table in ["txn", "account", "origin", "source", "txn_split"] {
        assert_eq!(
            w.one::<i64>(&format!("SELECT COUNT(*) FROM {table}"), &[]),
            0,
            "{table}"
        );
    }
}

// ---------------------------------------------------------------------------------------------
// 2. A line by hand
// ---------------------------------------------------------------------------------------------

#[test]
fn a_hand_line_is_entered_edited_and_trashed_on_any_account_and_there_is_no_void() {
    let w = world("hand_line");
    // An account no statement has ever been read into has hand lines too.
    let wallet = account_in(&w, "Wallet", "cash", "USD");
    let id = w.ok(
        "txn.add",
        json!({ "account_id": wallet, "posted_on": "2026-03-05", "amount": "12.00", "flow": "out",
                "title": "Lunch", "memo": "with Sam", "category_id": "category:food.dining" }),
    )["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    assert_eq!(
        w.one::<String>("SELECT entered FROM txn WHERE id = ?1", &[&id]),
        "hand"
    );
    assert_eq!(
        w.one::<String>("SELECT memo FROM txn WHERE id = ?1", &[&id]),
        "with Sam"
    );
    assert_eq!(
        parts(&w, &id),
        [("category:food.dining".to_owned(), -1_200)]
    );
    // There is no currency on a line: it is the account's.
    assert_eq!(
        w.one::<i64>(
            "SELECT COUNT(*) FROM pragma_table_info('txn') WHERE name = 'currency'",
            &[]
        ),
        0
    );
    // A hand line is edited: day, amount, memo, name; one part follows the amount it was the whole of.
    let edited = w.ok(
        "txn.edit",
        json!({ "id": id, "title": "Team lunch", "posted_on": "2026-03-06", "amount": "15.00", "flow": "out", "memo": null, "expected_rev": 0 }),
    );
    assert_eq!(edited["changed"], true);
    assert_eq!(
        w.one::<String>(
            "SELECT posted_on || ' ' || amount_minor FROM txn WHERE id = ?1",
            &[&id]
        ),
        "2026-03-06 -1500"
    );
    assert_eq!(
        w.one::<Option<String>>("SELECT memo FROM txn WHERE id = ?1", &[&id]),
        None
    );
    assert_eq!(
        parts(&w, &id),
        [("category:food.dining".to_owned(), -1_500)]
    );
    assert_eq!(
        w.ok(
            "txn.edit",
            json!({ "id": id, "amount": "15.00", "flow": "out"})
        )["changed"],
        false
    );
    assert_eq!(
        w.one::<String>("SELECT title FROM entity WHERE id = ?1", &[&id]),
        "Team lunch",
        "the title was saved by txn.edit in the same guarded revision"
    );
    assert!(
        w.refused("txn.edit", json!({ "id": id, "posted_on": "2026-02-30" }))
            .contains("real date")
    );
    assert!(
        w.refused("txn.edit", json!({ "id": id, "original_amount": "10.00"}))
            .contains("needs both")
    );
    // What a foreign purchase was charged is a pair.
    w.ok(
        "txn.edit",
        json!({ "id": id, "original_amount": "11.00", "original_currency": "EUR" }),
    );
    assert_eq!(
        w.one::<String>(
            "SELECT original_amount_minor || original_currency FROM txn WHERE id = ?1",
            &[&id]
        ),
        "-1100EUR"
    );
    // A wrong line is trashed like any item: there is no void.
    let error = w
        .vault()
        .execute(
            &w.registry,
            &Principal::owner("phone"),
            &Command::new("txn.void", json!({ "id": id })),
        )
        .expect_err("not a command");
    assert!(matches!(
        error,
        centraid_vault::VaultError::UnknownCommand { .. }
    ));
    let error = w
        .vault()
        .commit(|tx| {
            tx.connection().execute(
                "UPDATE txn SET status = 'void' WHERE id = ?1",
                [centraid_vault::id::parse_id_bytes(&id)?],
            )?;
            Ok(())
        })
        .expect_err("a status of the closed set");
    assert!(error.to_string().contains("FOREIGN KEY"), "{error}");
    w.ok("entity.trash", json!({ "id": id }));
    w.ok("entity.restore", json!({ "id": id }));
    // A line on an account that is not there is refused with a sentence.
    assert!(
        w.refused(
            "txn.add",
            json!({ "account_id": "nobody", "posted_on": "2026-03-05", "amount": "0.01", "flow": "in"})
        )
        .contains("That account is no longer here.")
    );
}

#[test]
fn a_line_a_csv_brought_in_once_is_an_arrival_and_a_hand_line() {
    let w = world("csv_arrival");
    let id = account(&w, "Everyday");
    let line = w.ok(
        "txn.add",
        json!({ "account_id": id, "posted_on": "2026-03-05", "amount": "7.00", "flow": "out",
                "title": "Old bank", "arrived_via": "csv", "arrived_label": "/home/me/export.csv" }),
    )["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    assert_eq!(
        w.one::<String>(
            "SELECT arrived_via || ' ' || arrived_label FROM entity WHERE id = ?1",
            &[&line]
        ),
        "csv export.csv"
    );
    // Not a follow: no origin and no source, and the line is the member's to edit.
    assert_eq!(w.one::<i64>("SELECT COUNT(*) FROM origin", &[]), 0);
    assert_eq!(w.one::<i64>("SELECT COUNT(*) FROM source", &[]), 0);
    assert_eq!(
        w.one::<String>("SELECT entered FROM txn WHERE id = ?1", &[&line]),
        "hand"
    );
    w.ok(
        "txn.edit",
        json!({ "id": line, "amount": "8.00", "flow": "out"}),
    );
    // A way in that does not bring in a line is refused.
    let outcome = w.run(
        "txn.add",
        json!({ "account_id": id, "posted_on": "2026-03-05", "amount": "0.01", "flow": "out",
                "arrived_via": "vcard", "arrived_label": "x.vcf" }),
    );
    assert_eq!(outcome.status, centraid_vault::CommandStatus::Failed);
}

// ---------------------------------------------------------------------------------------------
// 3. A statement
// ---------------------------------------------------------------------------------------------

#[test]
fn a_statement_is_followed_line_by_line_and_a_reimport_writes_nothing() {
    let w = world("statement");
    let id = account(&w, "Everyday");
    let first = import(&w, &id, &[GROCER, PAY, COFFEE]);
    assert_eq!(first["added"], 3);
    let grocer = stated(&w, GROCER.0);
    let before = w.stamp(&grocer);
    assert_eq!(
        w.one::<String>(
            "SELECT entered || ' ' || (account_id = ?2) FROM txn WHERE id = ?1",
            &[&grocer, &id]
        ),
        "statement 1"
    );
    // The bank's own words are kept as it said them.
    assert_eq!(
        w.one::<String>(
            "SELECT json_extract(stated, '$.line.memo') FROM source WHERE entity_id = ?1",
            &[&grocer]
        ),
        "m"
    );
    w.scratch.clock.advance_ms(60_000);
    let again = import(&w, &id, &[GROCER, PAY, COFFEE]);
    assert_eq!(
        (
            again["added"].as_i64(),
            again["updated"].as_i64(),
            again["unchanged"].as_i64()
        ),
        (Some(0), Some(0), Some(3))
    );
    assert_eq!(w.stamp(&grocer), before, "a re-import touches nothing");
    assert_eq!(w.one::<i64>("SELECT COUNT(*) FROM txn", &[]), 3);
    // A statement is an account's, not a phone's, and has no end.
    assert_eq!(
        w.one::<i64>(
            "SELECT COUNT(*) FROM origin WHERE device_id IS NOT NULL",
            &[]
        ),
        0
    );
    let reference = w.one::<String>("SELECT ref FROM origin WHERE system = 'statement'", &[]);
    assert!(
        w.refused(
            "follow.stop",
            json!({ "system": "statement", "ref": reference })
        )
        .contains("no end")
    );
    // One origin per account, whatever ref an import names, and the same line twice is one line.
    let other = w.ok(
        "follow.statement",
        json!({
            "origin": { "ref": "another-ref", "label": "Everyday", "fills": id },
            "records": [{ "external_id": GROCER.0, "fields": {
                "title": GROCER.3, "posted_on": GROCER.1, "amount": centraid_vault::commands::money::magnitude(GROCER.2, "USD"), "flow": centraid_vault::commands::money::flow(GROCER.2)} }],
        }),
    );
    assert_eq!(other["added"], 0);
    assert_eq!(
        w.one::<i64>(
            "SELECT COUNT(*) FROM origin WHERE system = 'statement'",
            &[]
        ),
        1
    );
}

#[test]
fn a_statement_line_edit_survives_a_re_import_and_the_banks_figure_is_read_beside_it() {
    let w = world("statement_edit");
    let id = account(&w, "Everyday");
    import(&w, &id, &[GROCER]);
    let grocer = stated(&w, GROCER.0);
    w.ok(
        "txn.categorize",
        json!({ "ids": [grocer], "category_id": "category:food.groceries" }),
    );
    w.ok(
        "txn.edit",
        json!({ "id": grocer, "memo": "weekly shop", "amount": "50.00", "flow": "out"}),
    );
    w.ok(
        "entity.retitle",
        json!({ "id": grocer, "title": "Groceries" }),
    );
    let restate = |day: &str, amount: i64| {
        w.ok(
            "follow.statement",
            json!({
                "origin": { "ref": id, "label": "Everyday", "fills": id },
                "records": [{ "external_id": GROCER.0, "fields": {
                    "title": "WHOLE FOODS MARKET", "posted_on": day, "amount": centraid_vault::commands::money::magnitude(amount, "USD"), "flow": centraid_vault::commands::money::flow(amount)} }],
            }),
        )
    };
    let line = |w: &World| {
        w.one::<String>(
            "SELECT posted_on || ' ' || amount_minor || ' ' || memo FROM txn WHERE id = ?1",
            &[&grocer],
        )
    };
    let read = |w: &World| {
        w.vault()
            .read(|c| follow::differences(c, &grocer))
            .expect("differences")
    };
    // The bank restates the day and the amount: the day the member left follows, their amount stays.
    let restated = restate("2026-03-09", -9_999);
    assert_eq!(restated["added"], 0);
    assert_eq!(line(&w), "2026-03-09 -5000 weekly shop");
    assert_eq!(w.one::<i64>("SELECT COUNT(*) FROM txn", &[]), 1);
    assert_eq!(
        parts(&w, &grocer),
        [("category:food.groceries".to_owned(), -5_000)]
    );
    assert_eq!(
        w.one::<String>("SELECT title FROM entity WHERE id = ?1", &[&grocer]),
        "Groceries"
    );
    let said = read(&w);
    assert_eq!(said.len(), 1, "{said:?}");
    assert_eq!(
        (
            said[0].field.as_str(),
            said[0].stated.clone(),
            said[0].held.clone()
        ),
        ("amount", json!("99.99"), json!("50.00")),
        "the statement's figure is readable"
    );
    // The same statement again writes nothing.
    let again = restate("2026-03-09", -9_999);
    assert_eq!(
        (again["updated"].as_i64(), again["unchanged"].as_i64()),
        (Some(0), Some(1))
    );
    // Restoring the figure to the statement's clears the difference.
    w.ok(
        "txn.edit",
        json!({ "id": grocer, "amount": "99.99", "flow": "out"}),
    );
    assert!(read(&w).is_empty());
    // The bank's own change reaches a line the member left alone, and its parts still add up.
    restate("2026-03-09", -9_000);
    assert_eq!(line(&w), "2026-03-09 -9000 weekly shop");
    assert_eq!(
        parts(&w, &grocer),
        [("category:food.groceries".to_owned(), -9_000)]
    );
    // A line in a transfer still keeps its account and direction.
    let other = account(&w, "Savings");
    let half = hand(&w, &other, "2026-03-09", 9_000, "From Everyday");
    w.ok(
        "txn.link_transfer",
        json!({ "id": grocer, "other_id": half }),
    );
    assert!(
        w.refused(
            "txn.edit",
            json!({ "id": grocer, "amount": "0.01", "flow": "in"})
        )
        .contains("unlink the transfer first")
    );
    // The line's origin never turns back into a hand line.
    let error = w
        .vault()
        .commit(|tx| {
            tx.connection().execute(
                "UPDATE txn SET entered = 'hand' WHERE id = ?1",
                [centraid_vault::id::parse_id_bytes(&grocer)?],
            )?;
            Ok(())
        })
        .expect_err("refused");
    assert!(
        error.to_string().contains("origin never changes"),
        "{error}"
    );
}

#[test]
fn a_pending_line_the_bank_posts_later_and_a_foreign_purchase_are_the_banks_word() {
    let w = world("statement_pending");
    let id = account(&w, "Everyday");
    let record = |status: &str| {
        json!({
            "origin": { "ref": id, "label": "Everyday", "fills": id },
            "records": [{ "external_id": "ofx:1", "fields": {
                "title": "CAFE ROMA", "posted_on": "2026-03-02", "amount": "11.00", "flow": "out",
                "status": status, "original_amount": "10.00", "original_currency": "EUR" } }],
        })
    };
    w.ok("follow.statement", record("pending"));
    let line = stated(&w, "ofx:1");
    assert_eq!(
        w.one::<String>("SELECT status FROM txn WHERE id = ?1", &[&line]),
        "pending"
    );
    assert_eq!(
        read(&w, |c| money::balance_on(c, &id, "2026-03-31")),
        Some(0)
    );
    assert_eq!(w.ok("follow.statement", record("posted"))["updated"], 1);
    assert_eq!(
        w.one::<String>(
            "SELECT status || ' ' || original_amount_minor || original_currency FROM txn WHERE id = ?1",
            &[&line]
        ),
        "posted -1000EUR"
    );
    assert_eq!(
        read(&w, |c| money::balance_on(c, &id, "2026-03-31")),
        Some(-1_100)
    );
}

#[test]
fn a_rule_names_and_files_a_line_when_it_is_added_and_a_correction_survives_a_re_import() {
    let w = world("statement_named");
    let id = account(&w, "Everyday");
    w.ok(
        "rule.add",
        json!({ "match_mode": "contains", "match_text": "blue coffee", "category_id": "category:food.dining",
                "display_name": "Blue Coffee" }),
    );
    import(&w, &id, &[COFFEE]);
    let coffee = stated(&w, COFFEE.0);
    assert_eq!(
        w.one::<String>("SELECT title FROM entity WHERE id = ?1", &[&coffee]),
        "Blue Coffee"
    );
    assert_eq!(
        w.one::<String>(
            "SELECT stated_title FROM source WHERE entity_id = ?1",
            &[&coffee]
        ),
        COFFEE.3
    );
    assert_eq!(
        parts(&w, &coffee),
        [("category:food.dining".to_owned(), COFFEE.2)]
    );
    w.ok(
        "entity.retitle",
        json!({ "id": coffee, "title": "Morning coffee" }),
    );
    w.ok(
        "txn.categorize",
        json!({ "ids": [coffee], "category_id": "category:fees" }),
    );
    import(&w, &id, &[COFFEE]);
    assert_eq!(parts(&w, &coffee), [("category:fees".to_owned(), COFFEE.2)]);
    assert_eq!(
        w.one::<String>("SELECT title FROM entity WHERE id = ?1", &[&coffee]),
        "Morning coffee"
    );
}

#[test]
fn a_statement_that_seems_to_be_a_hand_line_only_proposes_the_match_and_confirm_makes_it_one_line()
{
    let w = world("match");
    let id = account(&w, "Everyday");
    let by_hand = w.ok(
        "txn.add",
        json!({ "account_id": id, "posted_on": "2026-03-01", "amount": "42.50", "flow": "out",
                "title": "Whole Foods", "memo": "party food", "category_id": "category:food.groceries" }),
    )["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    let elsewhere = hand(&w, &id, "2026-03-01", -999, "Other amount");
    import(
        &w,
        &id,
        &[GROCER, ("csv:far", "2026-03-20", -4_250, "TOO LATE"), PAY],
    );
    let statement = stated(&w, GROCER.0);
    // Nothing merged: both lines are there, and the hand line is as it was.
    assert_eq!(w.one::<i64>("SELECT COUNT(*) FROM txn", &[]), 5);
    assert_eq!(
        w.one::<String>(
            "SELECT entered || posted_on || amount_minor FROM txn WHERE id = ?1",
            &[&by_hand]
        ),
        "hand2026-03-01-4250"
    );
    let proposals = read(&w, |c| txn::proposed_matches(c, &id));
    assert_eq!(
        proposals,
        [txn::Proposal {
            hand_id: by_hand.clone(),
            statement_id: statement.clone()
        }],
        "the same amount within a few days, and nothing else"
    );
    // A confirm that is not a hand line against a statement line is refused.
    for (a, b) in [(&statement, &by_hand), (&by_hand, &elsewhere)] {
        assert!(
            w.refused(
                "txn.confirm_match",
                json!({ "hand_id": a, "statement_id": b })
            )
            .contains("hand")
        );
    }
    // Confirm: the statement's day and amount win; the hand line's category, memo and name carry over.
    w.ok(
        "txn.confirm_match",
        json!({ "hand_id": by_hand, "statement_id": statement }),
    );
    assert_eq!(
        w.one::<i64>("SELECT COUNT(*) FROM txn", &[]),
        4,
        "the statement's own row is gone"
    );
    assert_eq!(
        w.one::<i64>("SELECT COUNT(*) FROM entity WHERE id = ?1", &[&statement]),
        0
    );
    assert_eq!(
        w.one::<String>(
            "SELECT entered || posted_on || amount_minor || memo FROM txn WHERE id = ?1",
            &[&by_hand]
        ),
        "statement2026-03-02-4250party food"
    );
    assert_eq!(
        parts(&w, &by_hand),
        [("category:food.groceries".to_owned(), -4_250)]
    );
    assert_eq!(
        w.one::<String>("SELECT title FROM entity WHERE id = ?1", &[&by_hand]),
        "Whole Foods"
    );
    // The statement states the line now, and the member's edits to it stand.
    assert_eq!(stated(&w, GROCER.0), by_hand);
    assert!(read(&w, |c| txn::proposed_matches(c, &id)).is_empty());
    // Importing the same statement again finds the line and writes nothing.
    let again = import(&w, &id, &[GROCER]);
    assert_eq!(
        (again["added"].as_i64(), again["unchanged"].as_i64()),
        (Some(0), Some(1))
    );
    assert_eq!(w.one::<i64>("SELECT COUNT(*) FROM txn", &[]), 4);
}

/// How many dismissals a vault holds.
fn dismissals(w: &World) -> i64 {
    w.one::<i64>("SELECT COUNT(*) FROM txn_match_dismissal", &[])
}

#[test]
fn a_dismissed_pair_is_not_proposed_again_and_the_other_pairs_still_are() {
    let w = world("dismiss");
    let id = account(&w, "Everyday");
    let by_hand = hand(&w, &id, "2026-03-01", -4_250, "Whole Foods");
    import(
        &w,
        &id,
        &[
            GROCER,
            ("csv:twin", "2026-03-02", -4_250, "WHOLE FOODS MKT 9"),
        ],
    );
    let (first, twin) = (stated(&w, GROCER.0), stated(&w, "csv:twin"));
    let proposed = |w: &World| read(w, |c| txn::proposed_matches(c, &id));
    assert_eq!(proposed(&w).len(), 2, "one hand line, two seeming matches");

    let said = w.ok(
        "txn.dismiss_match",
        json!({ "hand_id": by_hand, "statement_id": first }),
    );
    assert_eq!(said["dismissed"], true);
    assert_eq!(
        proposed(&w),
        [txn::Proposal {
            hand_id: by_hand.clone(),
            statement_id: twin.clone()
        }],
        "the dismissed pair is gone and the other is not"
    );
    // Importing the same statement again does not bring the pair back.
    import(&w, &id, &[GROCER]);
    assert_eq!(proposed(&w).len(), 1);
    // Saying it twice is one dismissal.
    let again = w.ok(
        "txn.dismiss_match",
        json!({ "hand_id": by_hand, "statement_id": first }),
    );
    assert_eq!(
        (again["dismissed"].clone(), dismissals(&w)),
        (json!(false), 1)
    );
    // A dismissal is not a confirmation: nothing merged, and the pair can still be confirmed.
    assert_eq!(w.one::<i64>("SELECT COUNT(*) FROM txn", &[]), 3);
    w.ok(
        "txn.confirm_match",
        json!({ "hand_id": by_hand, "statement_id": first }),
    );
    assert_eq!(w.one::<i64>("SELECT COUNT(*) FROM txn", &[]), 2);
}

#[test]
fn only_a_hand_line_against_a_statement_line_of_one_account_is_dismissed() {
    let w = world("dismiss_refused");
    let (one, two) = (account(&w, "Everyday"), account(&w, "Savings"));
    let by_hand = hand(&w, &one, "2026-03-01", -4_250, "Whole Foods");
    let other_hand = hand(&w, &one, "2026-03-01", -4_250, "Whole Foods again");
    let elsewhere = hand(&w, &two, "2026-03-01", -4_250, "Elsewhere");
    import(&w, &one, &[GROCER]);
    import(
        &w,
        &two,
        &[("csv:two", "2026-03-02", -4_250, "WHOLE FOODS MKT 2")],
    );
    let (statement, far) = (stated(&w, GROCER.0), stated(&w, "csv:two"));
    for (a, b) in [
        (&statement, &by_hand),
        (&by_hand, &other_hand),
        (&by_hand, &"nobody".to_owned()),
    ] {
        w.refused(
            "txn.dismiss_match",
            json!({ "hand_id": a, "statement_id": b }),
        );
    }
    assert!(
        w.refused(
            "txn.dismiss_match",
            json!({ "hand_id": by_hand, "statement_id": far })
        )
        .contains("one account")
    );
    let _ = elsewhere;
    assert_eq!(dismissals(&w), 0, "nothing was written");
}

#[test]
fn purging_either_line_removes_the_dismissal_and_confirming_the_hand_line_clears_its_others() {
    let w = world("dismiss_purge");
    let id = account(&w, "Everyday");
    let kept_hand = hand(&w, &id, "2026-03-01", -4_250, "Whole Foods");
    let doomed_hand = hand(&w, &id, "2026-03-01", -4_250, "Whole Foods too");
    import(
        &w,
        &id,
        &[
            GROCER,
            ("csv:twin", "2026-03-02", -4_250, "WHOLE FOODS MKT 9"),
        ],
    );
    let (first, twin) = (stated(&w, GROCER.0), stated(&w, "csv:twin"));
    for (h, s) in [
        (&kept_hand, &first),
        (&kept_hand, &twin),
        (&doomed_hand, &first),
    ] {
        w.ok(
            "txn.dismiss_match",
            json!({ "hand_id": h, "statement_id": s }),
        );
    }
    assert_eq!(dismissals(&w), 3);
    // A hand line forgotten for good takes its dismissals with it.
    w.ok("entity.trash", json!({ "id": doomed_hand }));
    assert_eq!(
        dismissals(&w),
        3,
        "the trash keeps them: it can be restored"
    );
    w.ok("entity.purge", json!({ "id": doomed_hand }));
    assert_eq!(dismissals(&w), 2);
    // So does a statement line.
    w.ok("entity.trash", json!({ "id": twin }));
    w.ok("entity.purge", json!({ "id": twin }));
    assert_eq!(dismissals(&w), 1);
    // Confirming the hand line against the other statement line makes it a statement line, which
    // is nobody's hand line: what it was told not to match is gone, and so is the purged one's.
    w.ok(
        "txn.dismiss_match",
        json!({ "hand_id": kept_hand, "statement_id": first }),
    );
    w.ok(
        "txn.confirm_match",
        json!({ "hand_id": kept_hand, "statement_id": first }),
    );
    assert_eq!(dismissals(&w), 0);
}

#[test]
fn a_line_in_a_transfer_or_a_split_that_would_change_amount_is_not_confirmed_silently() {
    let w = world("match_refused");
    let id = account(&w, "Everyday");
    let split = hand(&w, &id, "2026-03-01", -1_000, "Mixed");
    w.ok(
        "txn.split",
        json!({ "id": split, "splits": [
            { "category_id": "category:food.groceries", "amount": "6.00", "flow": "out"},
            { "category_id": "category:shopping.general", "amount": "4.00", "flow": "out"} ] }),
    );
    import(&w, &id, &[("csv:s", "2026-03-01", -1_100, "MIXED SHOP")]);
    let statement = stated(&w, "csv:s");
    assert!(
        w.refused(
            "txn.confirm_match",
            json!({ "hand_id": split, "statement_id": statement })
        )
        .contains("split it again")
    );
    // The same amount carries every part over.
    import(&w, &id, &[("csv:t", "2026-03-02", -1_000, "MIXED SHOP 2")]);
    let same = stated(&w, "csv:t");
    w.ok(
        "txn.confirm_match",
        json!({ "hand_id": split, "statement_id": same }),
    );
    assert_eq!(parts(&w, &split).len(), 2);
    // A line in a transfer is unlinked first.
    let savings = account(&w, "Savings");
    let out = hand(&w, &id, "2026-04-01", -500, "To savings");
    let into = hand(&w, &savings, "2026-04-01", 500, "From everyday");
    w.ok("txn.link_transfer", json!({ "id": out, "other_id": into }));
    import(&w, &id, &[("csv:u", "2026-04-01", -500, "TRANSFER OUT")]);
    let again = stated(&w, "csv:u");
    assert!(
        w.refused(
            "txn.confirm_match",
            json!({ "hand_id": out, "statement_id": again })
        )
        .contains("transfer")
    );
}

// ---------------------------------------------------------------------------------------------
// 4. Splits, and the one rule that they add up
// ---------------------------------------------------------------------------------------------

#[test]
fn a_line_has_one_part_several_or_none_and_the_parts_add_up_to_the_amount() {
    let w = world("splits");
    let id = account(&w, "Everyday");
    let line = hand(&w, &id, "2026-03-01", -1_000, "Costco");
    assert!(parts(&w, &line).is_empty(), "uncategorised: none");
    w.ok(
        "txn.categorize",
        json!({ "ids": [line], "category_id": "category:food.groceries" }),
    );
    assert_eq!(
        parts(&w, &line),
        [("category:food.groceries".to_owned(), -1_000)]
    );
    let three = json!({ "id": line, "splits": [
        { "category_id": "category:food.groceries", "amount": "6.00", "flow": "out", "memo": "food" },
        { "category_id": "category:shopping.general", "amount": "3.00", "flow": "out"},
        { "category_id": "category:health.care", "amount": "1.00", "flow": "out"} ] });
    let done = w.ok("txn.split", three.clone());
    assert_eq!(done["changed"], true);
    assert_eq!(parts(&w, &line).len(), 3);
    assert_eq!(w.ok("txn.split", three)["changed"], false);
    // The sentence says it first; the commit guard says it again whatever wrote the rows.
    assert!(
        w.refused(
            "txn.split",
            json!({ "id": line, "splits": [
                { "category_id": "category:food.groceries", "amount": "6.00", "flow": "out"},
                { "category_id": "category:health.care", "amount": "1.00", "flow": "out"} ] })
        )
        .contains("add up")
    );
    assert!(
        w.refused(
            "txn.split",
            json!({ "id": line, "splits": [
                { "category_id": "category:nope", "amount": "10.00", "flow": "out"} ] })
        )
        .contains("That category is no longer here.")
    );
    // A split line's amount is edited only with the new parts.
    assert!(
        w.refused(
            "txn.edit",
            json!({ "id": line, "amount": "20.00", "flow": "out"})
        )
        .contains("say how the new amount is split")
    );
    w.ok(
        "txn.edit",
        json!({ "id": line, "amount": "20.00", "flow": "out", "splits": [
            { "category_id": "category:food.groceries", "amount": "15.00", "flow": "out"},
            { "category_id": "category:health.care", "amount": "5.00", "flow": "out"} ] }),
    );
    // Filing the whole line under one category folds the parts; none clears them.
    w.ok(
        "txn.categorize",
        json!({ "ids": [line], "category_id": "category:fun.subscriptions" }),
    );
    assert_eq!(
        parts(&w, &line),
        [("category:fun.subscriptions".to_owned(), -2_000)]
    );
    let cleared = w.ok(
        "txn.categorize",
        json!({ "ids": [line], "category_id": null }),
    );
    assert_eq!(cleared["changed"], 1);
    assert!(parts(&w, &line).is_empty());
    // An archived category is not a place to file.
    w.ok(
        "flag.set",
        json!({ "id": "category:fees", "flag": "archived" }),
    );
    assert!(
        w.refused(
            "txn.categorize",
            json!({ "ids": [line], "category_id": "category:fees" })
        )
        .contains("archived")
    );
}

/// The commit guard holds the sum for every write path: each one is tried with raw SQL (what any
/// future command, restore or import would do) and each fails the whole commit, with nothing kept.
#[test]
fn every_path_that_writes_a_line_or_its_parts_is_held_to_the_sum_by_the_commit_guard() {
    let w = world("sum_guard");
    let id = account(&w, "Everyday");
    let line = hand(&w, &id, "2026-03-01", -1_000, "Costco");
    w.ok(
        "txn.split",
        json!({ "id": line, "splits": [
            { "category_id": "category:food.groceries", "amount": "6.00", "flow": "out"},
            { "category_id": "category:shopping.general", "amount": "4.00", "flow": "out"} ] }),
    );
    let fresh = w.mint();
    let line_sql = common::sql_id(&line);
    let fresh_sql = common::sql_id(&fresh);
    let id_sql = common::sql_id(&id);
    let fees_sql = common::sql_id("category:fees");
    let attempts: Vec<(&str, String)> = vec![
        ("delete a part", format!("DELETE FROM txn_split WHERE txn_id = {line_sql} AND position = 2")),
        (
            "change a part's amount",
            format!("UPDATE txn_split SET amount_minor = -500 WHERE txn_id = {line_sql} AND position = 1"),
        ),
        (
            "add a part",
            format!("INSERT INTO txn_split (txn_id, position, category_id, amount_minor) VALUES ({line_sql}, 3, {fees_sql}, -1)"),
        ),
        ("change the line's amount", format!("UPDATE txn SET amount_minor = -1_001 WHERE id = {line_sql}")),
        (
            "move a part to another line's key",
            format!("UPDATE txn_split SET position = 1.5 WHERE txn_id = {line_sql} AND position = 1; UPDATE txn_split SET amount_minor = 0 WHERE txn_id = {line_sql} AND position = 1.5"),
        ),
        (
            "a new line born with parts that do not add up",
            format!(
                "INSERT INTO entity (id, kind, title, created_at, updated_at) VALUES ({fresh_sql}, 'txn', 'N', 1772355600000, 1772355600000);
                 INSERT INTO txn (id, account_id, posted_on, amount_minor, entered) VALUES ({fresh_sql}, {id_sql}, '2026-03-01', -10, 'hand');
                 INSERT INTO txn_split (txn_id, position, category_id, amount_minor) VALUES ({fresh_sql}, 1, {fees_sql}, -9)"
            ),
        ),
    ];
    for (what, sql) in attempts {
        let error = w
            .vault()
            .commit(|tx| {
                tx.connection().execute_batch(&sql)?;
                Ok(())
            })
            .expect_err(what);
        let text = error.to_string();
        assert!(text.contains("add up"), "{what}: {text}");
    }
    // Nothing of any attempt stayed.
    assert_eq!(parts(&w, &line).len(), 2);
    assert_eq!(
        w.one::<i64>("SELECT amount_minor FROM txn WHERE id = ?1", &[&line]),
        -1_000
    );
    assert_eq!(w.one::<i64>("SELECT COUNT(*) FROM txn", &[]), 1);
    // The same rows written so that they do add up are one commit that lands.
    w.commit(|tx| {
        tx.connection().execute_batch(&format!(
            "UPDATE txn SET amount_minor = -1001 WHERE id = {line_sql};
             UPDATE txn_split SET amount_minor = -601 WHERE txn_id = {line_sql} AND position = 1"
        ))?;
        Ok(())
    });
    // A line with no parts is uncategorised, and always holds.
    w.commit(|tx| {
        tx.connection().execute_batch(&format!(
            "DELETE FROM txn_split WHERE txn_id = {line_sql}; UPDATE txn SET amount_minor = -5 WHERE id = {line_sql}"
        ))?;
        Ok(())
    });
}

// ---------------------------------------------------------------------------------------------
// 5. A purged category
// ---------------------------------------------------------------------------------------------

#[test]
fn a_purged_category_refiles_its_parts_under_its_group_and_the_line_keeps_summing() {
    let w = world("purge_category");
    let id = account(&w, "Everyday");
    let beans = w.ok(
        "category.add",
        json!({ "title": "Beans", "parent_id": "category:food" }),
    )["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    let split = hand(&w, &id, "2026-03-01", -1_000, "Mixed");
    w.ok(
        "txn.split",
        json!({ "id": split, "splits": [
            { "category_id": beans, "amount": "6.00", "flow": "out"},
            { "category_id": "category:health.care", "amount": "4.00", "flow": "out"} ] }),
    );
    let whole = hand(&w, &id, "2026-03-02", -300, "Only beans");
    w.ok(
        "txn.categorize",
        json!({ "ids": [whole], "category_id": beans }),
    );
    // A line whose parts would then name one category twice shows it once.
    let twice = hand(&w, &id, "2026-03-03", -500, "Twice");
    w.ok(
        "txn.split",
        json!({ "id": twice, "splits": [
            { "category_id": beans, "amount": "2.00", "flow": "out", "memo": "first" },
            { "category_id": "category:food", "amount": "3.00", "flow": "out", "memo": "second" } ] }),
    );
    w.ok("entity.purge", json!({ "id": beans }));
    assert_eq!(parts(&w, &twice), [("category:food".to_owned(), -500)]);
    // The part named the category's group now, and the other part is where it was.
    assert_eq!(
        parts(&w, &split),
        [
            ("category:food".to_owned(), -600),
            ("category:health.care".to_owned(), -400)
        ]
    );
    assert_eq!(parts(&w, &whole), [("category:food".to_owned(), -300)]);
}

#[test]
fn an_ungrouped_category_purge_refuses_multi_part_lines_until_explicit_reassignment() {
    // E3 owner decision, 2026-11-29: ungrouped category removal must not erase other parts.
    let w = world("purge_ungrouped_split");
    let account = account(&w, "Everyday");
    let pets = category(&w, "Pets", None);
    let line = w.ok(
        "txn.add",
        json!({
            "account_id": account,
            "posted_on": "2026-03-01",
            "amount": "5.00", "flow": "out",
            "title": "Mixed care",
            "splits": [
                { "category_id": pets, "amount": "2.00", "flow": "out", "memo": "food" },
                { "category_id": "category:health.care", "amount": "3.00", "flow": "out", "memo": "clinic" }
            ]
        }),
    )["id"]
        .as_str()
        .expect("transaction id")
        .to_owned();
    // Repeated uses of one category are still distinct parts and must receive the same protection.
    let repeated = w.ok(
        "txn.add",
        json!({
            "account_id": account, "posted_on": "2026-03-02", "amount": "5.00", "flow": "out",
            "title": "Repeated category",
            "splits": [
                { "category_id": pets, "amount": "0.50", "flow": "out", "memo": "small" },
                { "category_id": pets, "amount": "1.50", "flow": "out", "memo": "large" },
                { "category_id": "category:health.care", "amount": "3.00", "flow": "out", "memo": "clinic" }
            ]
        }),
    )["id"]
        .as_str()
        .expect("transaction id")
        .to_owned();
    w.ok(
        "budget.set",
        json!({
            "month": "2026-03", "category_id": pets, "amount": "200.00"
        }),
    );
    w.ok(
        "budget.set",
        json!({
            "month": "2026-03", "category_id": "category:health.care", "amount": "300.00"
        }),
    );
    let split_rows = |id: &str| {
        w.vault().read(|connection| {
            let mut statement = connection.prepare(
                "SELECT position, category_id, amount_minor, memo FROM txn_split WHERE txn_id = ?1 ORDER BY position"
            )?;
            Ok(statement.query_map([centraid_vault::id::parse_id_bytes(id)?], |row| {
                Ok((row.get::<_, f64>(0)?, centraid_vault::id::get_id(row,1)?, row.get::<_, i64>(2)?, row.get::<_, Option<String>>(3)?))
            })?.collect::<rusqlite::Result<Vec<_>>>()?)
        }).expect("split rows")
    };
    let budgets = || {
        w.vault().read(|connection| {
        let mut statement = connection.prepare(
            "SELECT category_id, amount_minor, carry FROM budget WHERE month = '2026-03' ORDER BY category_id"
        )?;
        Ok(statement.query_map([], |row| {
            Ok((centraid_vault::id::get_id(row,0)?, row.get::<_, i64>(1)?, row.get::<_, bool>(2)?))
        })?.collect::<rusqlite::Result<Vec<_>>>()?)
    }).expect("budget rows")
    };
    let parts_before = [split_rows(&line), split_rows(&repeated)];
    let budgets_before = budgets();
    let writes_before = w.one::<i64>("SELECT writes FROM vault", &[]);
    let reason = w.refused("entity.purge", json!({ "id": pets }));
    assert!(reason.contains("2 transactions"), "{reason}");
    assert!(reason.contains("Reassign their parts"), "{reason}");
    assert_eq!(
        split_rows(&line),
        parts_before[0],
        "refusal preserves each part, memo, and position"
    );
    assert_eq!(
        split_rows(&repeated),
        parts_before[1],
        "repeated-category parts remain distinct and intact"
    );
    assert_eq!(
        budgets(),
        budgets_before,
        "refusal leaves both category budgets untouched"
    );
    assert_eq!(
        w.one::<i64>("SELECT writes FROM vault", &[]),
        writes_before,
        "refusal commits no writes"
    );
    assert_eq!(
        w.one::<i64>("SELECT amount_minor FROM txn WHERE id = ?1", &[&line]),
        -500
    );
    assert_eq!(
        w.one::<i64>(
            "SELECT COUNT(*) FROM entity WHERE id = ?1 AND deleted_at IS NULL",
            &[&pets]
        ),
        1
    );

    // An explicit member reassignment preserves the line's amount before purge is retried.
    w.ok(
        "txn.categorize",
        json!({ "ids": [line, repeated], "category_id": "category:health.care" }),
    );
    w.ok("entity.purge", json!({ "id": pets }));
    assert_eq!(
        parts(&w, &line),
        [("category:health.care".to_owned(), -500)]
    );
    assert_eq!(
        parts(&w, &repeated),
        [("category:health.care".to_owned(), -500)]
    );
    assert_eq!(
        w.one::<i64>("SELECT amount_minor FROM txn WHERE id = ?1", &[&line]),
        -500
    );
    assert_eq!(
        w.one::<i64>("SELECT amount_minor FROM txn WHERE id = ?1", &[&repeated]),
        -500
    );

    // Even a lone category part blocks an ungrouped purge until explicitly reassigned.
    let lone_category = category(&w, "One part", None);
    let lone = hand(&w, &account, "2026-03-03", -125, "Single category");
    w.ok(
        "txn.categorize",
        json!({ "ids": [lone], "category_id": lone_category }),
    );
    let lone_before = split_rows(&lone);
    let lone_writes = w.one::<i64>("SELECT writes FROM vault", &[]);
    let reason = w.refused("entity.purge", json!({ "id": lone_category }));
    assert!(reason.contains("1 transaction"), "{reason}");
    assert_eq!(
        split_rows(&lone),
        lone_before,
        "single part is unchanged on refusal"
    );
    assert_eq!(
        w.one::<i64>("SELECT writes FROM vault", &[]),
        lone_writes,
        "single-part refusal commits no writes"
    );
    w.ok(
        "txn.categorize",
        json!({ "ids": [lone], "category_id": "category:health.care" }),
    );
    w.ok("entity.purge", json!({ "id": lone_category }));
    assert_eq!(
        parts(&w, &lone),
        [("category:health.care".to_owned(), -125)]
    );
    assert_eq!(
        w.one::<i64>("SELECT amount_minor FROM txn WHERE id = ?1", &[&lone]),
        -125
    );
}

// ---------------------------------------------------------------------------------------------
// 6. Transfers
// ---------------------------------------------------------------------------------------------

fn move_money(w: &World, from: &str, to: &str) -> Value {
    json!({
        "id":w.mint(),"other_id":w.mint(),"account_id":from,"to_account_id":to,
        "amount": "25.00","posted_on":"2026-02-28","title":"Card payment","memo":"For February"
    })
}

#[test]
fn one_transfer_has_two_distinct_lines_and_replay_adds_nothing() {
    let w = world("one_transfer");
    let bank = account(&w, "Checking");
    let savings = account(&w, "Savings");
    let mut input = move_money(&w, &bank, &savings);
    input["from_rev"] = json!(0);
    input["to_rev"] = json!(0);
    let made = w.ok("txn.transfer", input.clone());
    assert_eq!(made["created_ids"], json!([input["id"], input["other_id"]]));
    assert!(w.refused("txn.transfer", input).contains("already"));
    assert_eq!(
        w.one::<i64>(
            "SELECT COUNT(*) FROM txn WHERE entered='hand' AND memo='For February'",
            &[]
        ),
        2
    );
    assert_eq!(
        w.one::<i64>("SELECT COUNT(*) FROM transfer WHERE made_together", &[]),
        1
    );
    for (account, amount) in [(&bank, -2500), (&savings, 2500)] {
        assert_eq!(
            read(&w, |c| money::balance_on(c, account, "2026-02-28")),
            Some(amount)
        );
    }
    let targets =
        json!([{"id":made["id"],"expected_rev":0},{"id":made["other_id"],"expected_rev":0}]);
    w.ok("history.restore_many", json!({"trash_items":targets}));
    for account in [&bank, &savings] {
        assert_eq!(
            read(&w, |c| money::balance_on(c, account, "2026-02-28")),
            Some(0)
        );
    }
    assert_eq!(
        w.one::<i64>(
            "SELECT COUNT(*) FROM entity WHERE kind='txn' AND deleted_at IS NOT NULL",
            &[]
        ),
        2
    );
}

#[test]
fn one_transfer_refuses_invalid_or_stale_sides_before_creating_either() {
    let w = world("move_refusals");
    let a = account(&w, "Bank");
    let b = account(&w, "Cash");
    let eur = account_in(&w, "Euros", "checking", "EUR");
    let base = move_money(&w, &a, &b);
    for (field, bad) in [
        ("to_account_id", json!(a)),
        ("to_account_id", json!(eur)),
        ("account_id", json!(w.mint())),
        ("to_amount", json!("24.99")),
        ("posted_on", json!("2026-02-29")),
        ("from_rev", json!(300)),
        ("to_rev", json!(100)),
        ("other_id", base["id"].clone()),
        ("other_id", json!("not an id")),
        ("amount", json!("-0.01")),
        ("amount", json!("0.00")),
        ("to_amount", json!("0.00")),
        ("id", json!(b)),
    ] {
        let mut input = base.clone();
        input[field] = bad;
        assert!(!w.refused("txn.transfer", input).is_empty());
        assert_eq!(w.one::<i64>("SELECT COUNT(*) FROM txn", &[]), 0);
    }
    let mut good = move_money(&w, &a, &eur);
    good["to_amount"] = json!("23.33");
    w.ok("txn.transfer", good);
    assert_eq!(
        read(&w, |c| money::balance_on(c, &eur, "2026-03-01")),
        Some(2333)
    );
    assert_eq!(
        read(&w, |c| money::balance_on(c, &a, "2026-03-01")),
        Some(-2500)
    );
}

#[test]
fn statements_confirm_the_two_sides_in_either_order_without_breaking_the_transfer() {
    for inbound_first in [true, false] {
        let w = world(if inbound_first {
            "in_first"
        } else {
            "out_first"
        });
        let a = account(&w, "Bank");
        let b = account_in(&w, "Euros", "checking", "EUR");
        let mut input = move_money(&w, &a, &b);
        input["to_amount"] = json!("23.00");
        let made = w.ok("txn.transfer", input);
        let mut sides = [
            (&a, "id", "bank:out", -2500),
            (&b, "other_id", "bank:in", 2300),
        ];
        if inbound_first {
            sides.reverse();
        }
        for (account, key, ext, amount) in sides {
            let hand = made[key].as_str().unwrap();
            import(&w, account, &[(ext, "2026-03-01", amount, "Transfer")]);
            let line = stated(&w, ext);
            assert_ne!(line, hand);
            let proposals = read(&w, |c| txn::proposed_matches(c, account));
            assert_eq!(proposals.len(), 1);
            assert_eq!(proposals[0].hand_id, hand);
            assert_eq!(proposals[0].statement_id, line);
            w.ok(
                "txn.confirm_match",
                json!({"hand_id":hand,"statement_id":line}),
            );
            assert_eq!(stated(&w, ext), hand);
            assert_eq!(
                w.one::<i64>(
                    "SELECT COUNT(*) FROM transfer WHERE outflow_id=?1 AND inflow_id=?2",
                    &[
                        made["id"].as_str().unwrap(),
                        made["other_id"].as_str().unwrap()
                    ]
                ),
                1
            );
            import(&w, account, &[(ext, "2026-03-01", amount, "Transfer")]);
            assert_eq!(
                w.one::<i64>("SELECT COUNT(*) FROM txn WHERE account_id=?1", &[account]),
                1
            );
        }
        assert_eq!(
            w.one::<i64>("SELECT COUNT(*) FROM txn WHERE entered='statement'", &[]),
            2
        );
    }
}

#[test]
fn a_transfer_never_hides_a_fee_or_accepts_a_zero_side() {
    let w = world("transfer-magnitudes");
    let a = account(&w, "Everyday");
    let b = account(&w, "Savings");
    let day = "2026-03-05";
    let out = hand(&w, &a, day, -2000, "Sent");
    let into = hand(&w, &b, day, 3000, "Received");
    let zero_a = hand(&w, &a, day, 0, "Zero A");
    let zero_b = hand(&w, &b, day, 0, "Zero B");
    for (left, right) in [(&out, &zero_b), (&zero_a, &into), (&zero_a, &zero_b)] {
        assert!(
            w.refused("txn.link_transfer", json!({"id":left,"other_id":right}))
                .contains("positive")
        );
    }
    for (left, right) in [(&out, &into), (&into, &out)] {
        let why = w.refused("txn.link_transfer", json!({"id":left,"other_id":right}));
        assert!(
            why.contains("equal amounts") && why.contains("separate expense"),
            "{why}"
        );
    }
    assert_eq!(w.one::<i64>("SELECT COUNT(*) FROM transfer", &[]), 0);
    w.ok("txn.edit", json!({"id":into,"amount":"20"}));
    let previous = w.one::<i64>("SELECT MAX(seq) FROM revision WHERE entity_id=?1", &[&into]);
    w.ok("txn.link_transfer", json!({"id":into,"other_id":out}));
    assert!(
        w.refused("history.restore_version", json!({"id":into,"seq":previous}))
            .contains("equal amounts")
    );
    for (id, expected) in [(&into, 2000), (&out, -2000)] {
        for (amount, why) in [
            ("0", "positive"),
            ("30", "equal amounts"),
            ("19.99", "equal amounts"),
        ] {
            assert!(
                w.refused("txn.edit", json!({"id":id,"amount":amount}))
                    .contains(why)
            );
            assert_eq!(
                w.one::<i64>("SELECT amount_minor FROM txn WHERE id=?1", &[id]),
                expected
            );
        }
    }
    w.ok("entity.trash", json!({"id":into}));
    assert!(
        w.refused("txn.edit", json!({"id":out,"amount":"21"}))
            .contains("equal amounts")
    );
    w.ok("entity.restore", json!({"id":into}));
    w.ok("txn.edit", json!({"id":out,"memo":"From savings"}));
    hand(&w, &a, day, -125, "Bank fee");
    let spending = read(&w, |c| money::spending_in_month(c, "2026-03"));
    assert_eq!(
        spending.iter().map(|line| line.amount_minor).sum::<i64>(),
        -125
    );
    w.ok("txn.unlink_transfer", json!({"id":out}));
    w.ok("txn.edit", json!({"id":into,"amount":"30"}));
}

#[test]
fn correcting_an_account_currency_keeps_matching_transfer_values_even_across_scales() {
    let w = world("transfer-currency-correction");
    let a = account(&w, "Everyday");
    for currency in ["EUR", "JPY"] {
        let other = account_in(&w, currency, "checking", currency);
        let out = hand(&w, &a, "2026-03-05", -2000, "Sent");
        let into = hand(&w, &other, "2026-03-05", 1500, "Received");
        w.ok("txn.link_transfer", json!({"id":out,"other_id":into}));
        for (id, code) in [(&a, currency), (&other, "USD")] {
            let why = w.refused("account.edit", json!({"id":id,"currency":code}));
            assert!(why.contains("different amounts"), "{why}");
        }
        w.ok("txn.edit", json!({"id":into,"amount":"20"}));
        w.ok("account.edit", json!({"id":other,"currency":"USD"}));
        assert_eq!(
            w.one::<i64>("SELECT amount_minor FROM txn WHERE id=?1", &[&into]),
            2000
        );
    }
}

#[test]
fn a_transfer_pairs_two_lines_of_two_accounts_in_one_currency_or_two_and_goes_with_either_line() {
    let w = world("transfers");
    let usd = account_in(&w, "Everyday", "checking", "USD");
    let usd2 = account_in(&w, "Savings", "savings", "USD");
    let eur = account_in(&w, "Euro", "checking", "EUR");
    let out = hand(&w, &usd, "2026-03-05", -50_000, "To savings");
    let into = hand(&w, &usd2, "2026-03-05", 50_000, "From everyday");
    let snack = hand(&w, &usd, "2026-03-06", -700, "Snack");
    assert!(
        w.refused("txn.link_transfer", json!({ "id": out, "other_id": snack }))
            .contains("between two accounts")
    );
    let fee = hand(&w, &usd2, "2026-03-05", -300, "Fee");
    assert!(
        w.refused("txn.link_transfer", json!({ "id": out, "other_id": fee }))
            .contains("money out and the other money in")
    );
    assert!(
        w.refused("txn.link_transfer", json!({ "id": out, "other_id": out }))
            .contains("two different")
    );
    w.ok("txn.link_transfer", json!({ "id": into, "other_id": out }));
    // The lower id is `a`: one row for the pair, whichever half was named first.
    assert_eq!(
        w.one::<i64>(
            "SELECT COUNT(*) FROM transfer WHERE outflow_id IN (?1, ?2) AND inflow_id IN (?1, ?2)",
            &[&out, &into]
        ),
        1
    );
    assert_eq!(
        w.ok("txn.link_transfer", json!({ "id": out, "other_id": into }))["linked"],
        false
    );
    // A line is in at most one transfer.
    let refund = hand(&w, &usd2, "2026-03-07", 700, "Refund");
    assert!(
        w.refused(
            "txn.link_transfer",
            json!({ "id": refund, "other_id": out })
        )
        .contains("another transfer")
    );
    // Across currencies: what left one account is not what arrived in the other.
    let sent = hand(&w, &usd, "2026-03-08", -10_000, "To Euro");
    let got = hand(&w, &eur, "2026-03-08", 9_200, "From Everyday");
    w.ok("txn.link_transfer", json!({ "id": sent, "other_id": got }));
    assert_eq!(w.one::<i64>("SELECT COUNT(*) FROM transfer", &[]), 2);
    // A half keeps its account and its direction while it is paired.
    assert!(
        w.refused(
            "txn.edit",
            json!({ "id": got, "amount": "0.01", "flow": "out"})
        )
        .contains("keeps its direction")
    );
    assert!(
        w.refused("txn.edit", json!({ "id": got, "account_id": usd }))
            .contains("stays in its account")
    );
    w.ok(
        "txn.edit",
        json!({ "id": got, "amount": "93.00", "flow": "in"}),
    );
    // Neither half is spent: a movement of the member's own money is in no month's spending.
    assert!(
        read(&w, |c| money::spending_in_month(c, "2026-03"))
            .iter()
            .all(|spent| spent.amount_minor == -300
                || spent.amount_minor == -700
                || spent.amount_minor == 700)
    );
    // The pair goes with either line: purging one half takes the pair and leaves the other a plain line.
    w.ok("entity.trash", json!({ "id": got }));
    assert_eq!(
        w.one::<i64>("SELECT COUNT(*) FROM transfer", &[]),
        2,
        "a trashed half is restored with its pair"
    );
    w.ok("entity.purge", json!({ "id": got }));
    assert_eq!(w.one::<i64>("SELECT COUNT(*) FROM transfer", &[]), 1);
    assert_eq!(
        w.one::<i64>("SELECT COUNT(*) FROM entity WHERE id = ?1", &[&sent]),
        1
    );
    // Unlinking names the other half, so linking it again takes the act back.
    let unlinked = w.ok("txn.unlink_transfer", json!({ "id": into }));
    assert_eq!(unlinked["unlinked"], 1);
    assert_eq!(unlinked["replaced"]["other_id"], out.as_str());
    assert_eq!(w.one::<i64>("SELECT COUNT(*) FROM transfer", &[]), 0);
}

// ---------------------------------------------------------------------------------------------
// 7. Categories, budgets, rules
// ---------------------------------------------------------------------------------------------

#[test]
fn a_category_is_added_under_a_group() {
    let w = world("categories");
    let beans = w.ok(
        "category.add",
        json!({ "title": "Beans  & Co", "parent_id": "category:food" }),
    )["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    assert_eq!(
        w.one::<String>("SELECT key FROM grouping WHERE id = ?1", &[&beans]),
        "food.beans & co"
    );
    assert_eq!(
        w.one::<String>("SELECT parent_id FROM entity WHERE id = ?1", &[&beans]),
        "category:food"
    );
    assert!(
        w.refused(
            "category.add",
            json!({ "title": "beans & co", "parent_id": "category:food" })
        )
        .contains("already a category")
    );
    assert!(
        w.refused(
            "category.add",
            json!({ "title": "Deep", "parent_id": beans })
        )
        .contains("not under another category")
    );
    // The same name in another group is another category.
    w.ok(
        "category.add",
        json!({ "title": "Beans & Co", "parent_id": "category:fun" }),
    );
}

#[test]
fn budget_edits_resolve_only_a_unique_currency_and_write_no_copy_of_others() {
    let w = world("budgets");
    // Multi-currency budgets support explicit ISO currency codes independently of USD.
    let outcome = w.run(
        "budget.set",
        json!({ "month": "2026-03", "category_id": "category:food", "amount": "0.01", "currency": "eur" }),
    );
    assert_eq!(outcome.status, centraid_vault::CommandStatus::Failed);
    assert_eq!(
        w.ok(
            "budget.set",
            json!({ "month": "2026-03", "category_id": "category:food", "amount": "450.00", "currency": "EUR" }),
        )["changed"],
        true
    );
    let only = w.ok(
        "budget.set",
        json!({ "month": "2026-03", "category_id": "category:food", "amount": "550.00" }),
    );
    assert_eq!(only["budget_undo"]["currency"], "EUR");
    w.ok(
        "history.restore_many",
        json!({"budgets":[only["budget_undo"]]}),
    );
    let plan = json!({ "month": "2026-03", "category_id": "category:food", "currency":"USD", "amount": "600.00"});
    let revisions =
        |id: &str| w.one::<i64>("SELECT COUNT(*) FROM revision WHERE entity_id = ?1", &[id]);
    let before = revisions("category:food");
    assert_eq!(w.ok("budget.set", plan.clone())["changed"], true);
    assert_eq!(w.ok("budget.set", plan)["changed"], false);
    for mut patch in [
        json!({"carry":true}),
        json!({"amount":"1.00"}),
        json!({"amount":null}),
    ] {
        patch["month"] = json!("2026-03");
        patch["category_id"] = json!("category:food");
        assert!(w.refused("budget.set", patch).contains("currency"));
    }
    w.ok(
        "budget.set",
        json!({ "month": "2026-04", "category_id": "category:food", "amount": "700.00"}),
    );
    w.ok(
        "rule.add",
        json!({ "match_mode": "contains", "match_text": "grocer", "category_id": "category:food" }),
    );
    // A budget and a rule are outside their category's snapshot: no version of it was written.
    assert_eq!(revisions("category:food"), before);
    assert!(
        w.refused(
            "budget.set",
            json!({ "month": "2026-13", "category_id": "category:food", "amount": "0.01"})
        )
        .contains("real month")
    );
    assert!(
        w.refused(
            "budget.set",
            json!({ "month": "2026-05", "category_id": "category:food", "carry": true })
        )
        .contains("Set an amount")
    );
    assert_eq!(
        w.ok(
            "budget.set",
            json!({ "month": "2026-03", "category_id": "category:food", "currency":"USD", "carry": true })
        )["changed"],
        true
    );
    let month = read(&w, |c| money::budgets_of_month(c, "2026-03"));
    assert_eq!(
        month
            .iter()
            .map(|b| (
                b.category_id.as_str(),
                b.currency.as_str(),
                b.amount_minor,
                b.carry
            ))
            .collect::<Vec<_>>(),
        [
            ("category:food", "EUR", 45_000, false),
            ("category:food", "USD", 60_000, true),
        ]
    );
    // Setting the amount again keeps the carry it had.
    w.ok(
        "budget.set",
        json!({ "month": "2026-03", "category_id": "category:food", "currency":"USD", "amount": "650.00"}),
    );
    assert_eq!(
        w.one::<i64>(
            "SELECT carry FROM budget WHERE month = '2026-03' AND currency = 'USD'",
            &[]
        ),
        1
    );
    assert_eq!(
        w.ok(
            "budget.set",
            json!({ "month": "2026-03", "category_id": "category:food", "currency":"USD", "amount": null})
        )["changed"],
        true
    );
    assert_eq!(w.one::<i64>("SELECT COUNT(*) FROM budget", &[]), 2);
    assert_eq!(
        w.ok(
            "budget.set",
            json!({ "month": "2026-03", "category_id": "category:food", "currency": "EUR", "amount": null})
        )["changed"],
        true
    );
    assert_eq!(w.one::<i64>("SELECT COUNT(*) FROM budget", &[]), 1);
}

#[test]
fn a_carry_only_budget_edit_keeps_the_amount_and_undo_checks_both_fields() {
    let w = world("budget_patch");
    let mut plan = json!({ "month":"2026-03", "category_id":"category:food" });
    assert_eq!(
        w.run("budget.set", plan.clone()).status,
        centraid_vault::CommandStatus::Failed
    );
    plan["amount"] = json!("62.00");
    w.ok("budget.set", plan.clone());
    let carry = json!({ "month":"2026-03", "category_id":"category:food", "carry":true });
    let done = w.ok("budget.set", carry.clone());
    assert_eq!(done["replaced"], json!({"carry":false}));
    let undo = &done["budget_undo"];
    assert_eq!(
        undo["expected_current"],
        json!({"amount": "62.00", "carry":true})
    );
    assert_eq!(undo["restore"], json!({"amount": "62.00", "carry":false}));
    let same = w.ok("budget.set", carry.clone());
    assert_eq!(same["changed"], false);
    assert!(same["budget_undo"].is_null());
    w.ok("history.restore_many", json!({"budgets":[undo]}));
    assert_eq!(w.ok("budget.set", carry)["changed"], true);
    plan["amount"] = json!("70.00");
    w.ok("budget.set", plan.clone());
    assert!(
        w.refused("history.restore_many", json!({"budgets":[undo]}))
            .contains("changed since")
    );
    plan["amount"] = Value::Null;
    let deleted = w.ok("budget.set", plan);
    assert_eq!(
        deleted["budget_undo"]["restore"],
        json!({"amount": "70.00", "carry":true})
    );
    assert_eq!(w.one::<i64>("SELECT COUNT(*) FROM budget", &[]), 0);
}

#[test]
fn guarded_metadata_undo_restores_budget_and_checkpoint_only_when_the_written_state_is_current() {
    let w = world("guarded-metadata-undo");
    let first = w.ok(
        "budget.set",
        json!({ "month": "2026-03", "category_id": "category:food", "amount": "1.00"}),
    );
    let receipt = w.ok(
        "budget.set",
        json!({ "month": "2026-03", "category_id": "category:food", "amount": "2.00"}),
    )["budget_undo"]
        .clone();
    assert_eq!(receipt["restore"]["amount"], "1.00");
    assert_eq!(receipt["expected_current"]["amount"], "2.00");
    w.ok("history.restore_many", json!({ "budgets": [receipt] }));
    assert_eq!(
        w.one::<i64>(
            "SELECT amount_minor FROM budget WHERE category_id = ?1 AND month = '2026-03'",
            &["category:food"]
        ),
        100
    );

    let receipt = w.ok(
        "budget.set",
        json!({ "month": "2026-03", "category_id": "category:food", "amount": "3.00"}),
    )["budget_undo"]
        .clone();
    w.ok(
        "budget.set",
        json!({ "month": "2026-03", "category_id": "category:food", "carry": true }),
    );
    let candidate = w.ok("person.add", json!({ "title": "Undo candidate" }))["id"]
        .as_str()
        .expect("person id")
        .to_owned();
    assert!(
        w.refused(
            "history.restore_many",
            json!({
                "budgets": [receipt],
                "trash_items": [{ "id": &candidate, "expected_rev": 0 }]
            })
        )
        .contains("changed since")
    );
    assert_eq!(
        w.one::<i64>(
            "SELECT COUNT(*) FROM entity WHERE id = ?1 AND deleted_at IS NULL",
            &[&candidate]
        ),
        1
    );
    assert_eq!(
        w.one::<i64>(
            "SELECT amount_minor FROM budget WHERE category_id = ?1 AND month = '2026-03'",
            &["category:food"]
        ),
        300
    );

    let account = account(&w, "Receipt checking");
    let checkpoint = w.ok(
        "checkpoint.add",
        json!({ "account_id": &account, "day": "2026-03-01", "balance": "10.00"}),
    )["checkpoint_undo"]
        .clone();
    assert_eq!(checkpoint["expected_balance"], "10.00");
    assert_eq!(checkpoint["restore_balance"], Value::Null);
    w.ok(
        "history.restore_many",
        json!({ "checkpoints": [checkpoint] }),
    );
    assert_eq!(
        w.one::<i64>(
            "SELECT COUNT(*) FROM checkpoint WHERE account_id = ?1 AND day = '2026-03-01'",
            &[account.as_str()]
        ),
        0
    );

    let checkpoint = w.ok(
        "checkpoint.add",
        json!({ "account_id": &account, "day": "2026-03-01", "balance": "10.00"}),
    )["checkpoint_undo"]
        .clone();
    w.ok(
        "checkpoint.add",
        json!({ "account_id": &account, "day": "2026-03-01", "balance": "20.00"}),
    );
    assert!(
        w.refused(
            "history.restore_many",
            json!({ "checkpoints": [checkpoint] })
        )
        .contains("changed since")
    );
    assert_eq!(
        w.one::<i64>(
            "SELECT balance_minor FROM checkpoint WHERE account_id = ?1 AND day = '2026-03-01'",
            &[account.as_str()]
        ),
        2000
    );
    assert_eq!(first["changed"], true);
}

#[test]
fn of_two_equally_specific_rules_the_earlier_one_decides() {
    let w = world("rules_tie");
    let id = account(&w, "Everyday");
    import(&w, &id, &[COFFEE]);
    let rule = |words: &str, category: &str, name: &str| {
        w.ok(
            "rule.add",
            json!({ "match_mode": "contains", "match_text": words, "category_id": category,
                    "display_name": name }),
        )["id"]
            .as_str()
            .expect("a rule")
            .to_owned()
    };
    let earlier = rule("coffee", "category:food.dining", "Roasters");
    rule("blue", "category:shopping.general", "Blue Shop");
    let filed = || {
        let line = stated(&w, COFFEE.0);
        (
            parts(&w, &line)[0].0.clone(),
            w.one::<String>("SELECT title FROM entity WHERE id = ?1", &[&line]),
        )
    };
    w.ok("rule.apply", json!({}));
    assert_eq!(
        filed(),
        ("category:food.dining".to_owned(), "Roasters".to_owned())
    );
    import(
        &w,
        &id,
        &[("csv:eeeee", "2026-03-06", -900, "BLUE COFFEE KIOSK")],
    );
    assert_eq!(
        w.one::<String>(
            "SELECT title FROM entity WHERE id = ?1",
            &[&stated(&w, "csv:eeeee")]
        ),
        "Roasters"
    );
    w.ok("rule.edit", json!({ "id": earlier, "position": 9 }));
    w.ok("rule.apply", json!({ "overwrite": true }));
    assert_eq!(
        filed(),
        (
            "category:shopping.general".to_owned(),
            "Blue Shop".to_owned()
        )
    );
}

#[test]
fn a_rule_files_history_by_the_banks_words_the_most_specific_decides_and_a_split_line_is_left_alone()
 {
    let w = world("rules");
    let id = account(&w, "Everyday");
    import(
        &w,
        &id,
        &[
            GROCER,
            PAY,
            COFFEE,
            ("csv:ddddd", "2026-03-05", -8_000, "BLUE COFFEE ROASTERS"),
        ],
    );
    w.ok(
        "rule.add",
        json!({ "match_mode": "contains", "match_text": "coffee", "category_id": "category:food.dining" }),
    );
    w.ok(
        "rule.add",
        json!({ "match_mode": "contains", "match_text": "coffee", "min": "50.00",
                "category_id": "category:shopping.general", "display_name": "Roasters" }),
    );
    // The pattern is a JSON object the vault defines, with its version; the order is its position.
    assert_eq!(
        w.one::<String>(
            "SELECT '1' || match_mode FROM rule ORDER BY position LIMIT 1",
            &[]
        ),
        "1contains"
    );
    assert_eq!(
        w.strings(
            "SELECT display_name FROM rule WHERE display_name IS NOT NULL",
            &[]
        ),
        ["Roasters"]
    );
    let applied = w.ok("rule.apply", json!({}));
    assert_eq!(
        (
            applied["matched"].as_i64(),
            applied["recategorised"].as_i64()
        ),
        (Some(2), Some(2))
    );
    // The rule's name is the payee now; the bank's words stay what it said.
    let roasters = stated(&w, "csv:ddddd");
    assert_eq!(
        w.one::<String>("SELECT title FROM entity WHERE id = ?1", &[&roasters]),
        "Roasters"
    );
    assert_eq!(
        w.one::<String>(
            "SELECT stated_title FROM source WHERE entity_id = ?1",
            &[&roasters]
        ),
        "BLUE COFFEE ROASTERS"
    );
    let category = |external: &str| {
        parts(&w, &stated(&w, external))
            .first()
            .map(|p| p.0.clone())
    };
    assert_eq!(category(COFFEE.0).as_deref(), Some("category:food.dining"));
    assert_eq!(
        category("csv:ddddd").as_deref(),
        Some("category:shopping.general")
    );
    // A member's choice survives a second run, and only `overwrite` replaces it.
    w.ok(
        "txn.categorize",
        json!({ "ids": [stated(&w, COFFEE.0)], "category_id": "category:fees" }),
    );
    assert_eq!(w.ok("rule.apply", json!({}))["recategorised"], 0);
    assert_eq!(
        w.ok("rule.apply", json!({ "overwrite": true }))["recategorised"],
        1
    );
    assert_eq!(category(COFFEE.0).as_deref(), Some("category:food.dining"));
    // A line the member split is theirs, even with `overwrite`.
    let coffee = stated(&w, COFFEE.0);
    w.ok(
        "txn.split",
        json!({ "id": coffee, "splits": [
            { "category_id": "category:fees", "amount": "1.50", "flow": "out"},
            { "category_id": "category:fun.entertainment", "amount": "3.00", "flow": "out"} ] }),
    );
    assert_eq!(
        w.ok("rule.apply", json!({ "overwrite": true }))["recategorised"],
        0
    );
    assert_eq!(parts(&w, &coffee).len(), 2);
    // What matches is the statement's words, not the name the member gave.
    w.ok(
        "entity.retitle",
        json!({ "id": coffee, "title": "Morning" }),
    );
    w.ok(
        "txn.categorize",
        json!({ "ids": [coffee], "category_id": null }),
    );
    assert_eq!(w.ok("rule.apply", json!({}))["recategorised"], 1);
    // A rule is edited in place, in order, and an archived category is not a place to file.
    let first = w.strings("SELECT id FROM rule ORDER BY position", &[])[0].clone();
    w.ok(
        "rule.edit",
        json!({ "id": first, "match_text": "espresso", "position": 9 }),
    );
    assert_eq!(
        w.one::<String>("SELECT match_text FROM rule WHERE id = ?1", &[&first]),
        "espresso"
    );
    w.ok(
        "flag.set",
        json!({ "id": "category:fees", "flag": "archived" }),
    );
    assert!(
        w.refused(
            "rule.add",
            json!({ "match_mode": "is", "match_text": "x", "category_id": "category:fees" })
        )
        .contains("archived")
    );
    assert!(
        w.refused("rule.apply", json!({ "id": "no-such-rule" }))
            .contains("That rule is no longer here.")
    );
    assert_eq!(w.ok("rule.delete", json!({ "id": first }))["deleted"], true);
    assert_eq!(w.one::<i64>("SELECT COUNT(*) FROM rule", &[]), 1);
}

// ---------------------------------------------------------------------------------------------
// 8. What a month reads
// ---------------------------------------------------------------------------------------------

#[test]
fn spending_by_category_and_month_reads_the_one_table_and_leaves_out_what_is_not_spent() {
    let w = world("spending");
    let usd = account_in(&w, "Everyday", "checking", "USD");
    let eur = account_in(&w, "Euro", "checking", "EUR");
    let savings = account_in(&w, "Savings", "savings", "USD");
    let off = w.ok(
        "account.add",
        json!({ "title": "House", "type": "asset", "currency": "USD", "on_budget": false }),
    )["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    let lines = |account: &str, day: &str, amount: i64, category: Option<&str>| {
        let mut input = json!({ "account_id": account, "posted_on": day, "amount": centraid_vault::commands::money::magnitude(amount, "USD"), "flow": centraid_vault::commands::money::flow(amount)});
        if let Some(category) = category {
            input["category_id"] = json!(category);
        }
        w.ok("txn.add", input)["id"]
            .as_str()
            .expect("an id")
            .to_owned()
    };
    lines(&usd, "2026-03-01", -1_000, Some("category:food.groceries"));
    lines(&usd, "2026-03-31", -500, Some("category:food.groceries"));
    lines(&usd, "2026-04-01", -9_999, Some("category:food.groceries"));
    lines(&usd, "2026-03-10", -200, None);
    lines(&eur, "2026-03-11", -300, Some("category:food.groceries"));
    lines(&off, "2026-03-12", -7_000, Some("category:housing.home"));
    let split = lines(&usd, "2026-03-15", -1_000, None);
    w.ok(
        "txn.split",
        json!({ "id": split, "splits": [
            { "category_id": "category:food.groceries", "amount": "7.00", "flow": "out"},
            { "category_id": "category:shopping.general", "amount": "3.00", "flow": "out"} ] }),
    );
    let pending = lines(&usd, "2026-03-16", -555, Some("category:fees"));
    w.ok("txn.edit", json!({ "id": pending, "status": "pending" }));
    let out = lines(&usd, "2026-03-20", -2_000, None);
    let into = lines(&savings, "2026-03-20", 2_000, None);
    w.ok("txn.link_transfer", json!({ "id": out, "other_id": into }));
    let trashed = lines(
        &usd,
        "2026-03-21",
        -4_000,
        Some("category:fun.entertainment"),
    );
    w.ok("entity.trash", json!({ "id": trashed }));
    let march = read(&w, |c| money::spending_in_month(c, "2026-03"));
    let amount = |currency: &str, category: Option<&str>| {
        march
            .iter()
            .find(|s: &&Spent| s.currency == currency && s.category_id.as_deref() == category)
            .map(|s| s.amount_minor)
    };
    assert_eq!(
        amount("USD", Some("category:food.groceries")),
        Some(-1_000 - 500 - 700)
    );
    assert_eq!(amount("USD", Some("category:shopping.general")), Some(-300));
    assert_eq!(
        amount("USD", None),
        Some(-200),
        "an uncategorised line is its own row"
    );
    assert_eq!(
        amount("EUR", Some("category:food.groceries")),
        Some(-300),
        "a currency is never added to another"
    );
    assert_eq!(
        amount("USD", Some("category:housing.home")),
        None,
        "an account off the budget is not spent"
    );
    assert_eq!(
        amount("USD", Some("category:fees")),
        None,
        "a pending line is not spent yet"
    );
    assert_eq!(
        amount("USD", Some("category:fun.entertainment")),
        None,
        "a trashed line is gone"
    );
    assert_eq!(march.len(), 4, "{march:?}");
    assert_eq!(
        read(&w, |c| money::spending_in_month(c, "2026-04"))
            .iter()
            .map(|s| s.amount_minor)
            .collect::<Vec<_>>(),
        [-9_999]
    );
}

/// Each read a screen makes is a bounded walk of an index: no scan of a table and no sort.
#[test]
fn what_a_month_balance_and_proposal_read_each_walk_an_index_and_sort_nothing() {
    let w = world("plans");
    let id = account(&w, "Everyday");
    hand(&w, &id, "2026-03-01", -1, "x");
    let plan = |sql: &str, params: &[&dyn rusqlite::ToSql]| -> Vec<String> {
        read(&w, |c| {
            let mut statement = c.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?;
            let rows = statement
                .query_map(params, |row| row.get::<_, String>(3))?
                .collect::<rusqlite::Result<_>>()?;
            Ok(rows)
        })
    };
    let clean = |what: &str, plan: &[String]| {
        let joined = plan.join("\n");
        assert!(!joined.contains("TEMP B-TREE"), "{what}: {joined}");
        assert!(
            !plan
                .iter()
                .any(|line| line.starts_with("SCAN") && !line.contains("USING")),
            "{what}: {joined}"
        );
    };
    let spending = plan(money::SPENDING_OF_MONTH, &[&"2026-03-01", &"2026-04-01"]);
    clean("a month", &spending);
    assert!(
        spending.iter().any(|line| line.contains("txn_by_day")),
        "the month is a range of lines by day: {spending:?}"
    );
    let balance = plan(
        money::POSTED_BETWEEN,
        &[&id.as_str(), &"2026-01-01", &"2026-03-31"],
    );
    clean("a balance", &balance);
    assert!(
        balance
            .iter()
            .any(|line| line.contains("txn_by_account_day")),
        "{balance:?}"
    );
    let proposals = plan(txn::PROPOSALS, &[&id.as_str(), &3_i64]);
    clean("the proposals", &proposals);
    assert!(
        proposals
            .iter()
            .any(|line| line.contains("txn_hand_by_account")),
        "{proposals:?}"
    );
    assert!(
        proposals
            .iter()
            .any(|line| line.starts_with("SEARCH d USING PRIMARY KEY")),
        "a dismissed pair is a seek of the pair's key: {proposals:?}"
    );
    let purge = plan(
        "DELETE FROM txn_match_dismissal WHERE statement_id = ?1",
        &[&id.as_str()],
    );
    clean("a purged statement line's dismissals", &purge);
    assert!(
        purge
            .iter()
            .any(|line| line.contains("txn_match_dismissal_by_statement")),
        "{purge:?}"
    );
    let budgets = plan(money::BUDGETS_OF_MONTH, &[&"2026-03"]);
    clean("a month's budgets", &budgets);
    assert!(
        budgets.iter().any(|line| line.contains("budget_by_month")),
        "{budgets:?}"
    );
    let of_category = plan(money::PLANS_OF_CATEGORY, &[&"category:food"]);
    clean("a category's budgets", &of_category);
    assert!(
        of_category.iter().any(|line| line.contains("PRIMARY KEY")),
        "{of_category:?}"
    );
    // A real non-empty month aggregate comes back from the statement read: the one seeded line
    // contributes its exact signed amount and currency/category group.
    let month = read(&w, |c| money::spending_in_month(c, "2026-03"));
    assert_eq!(month.len(), 1, "{month:?}");
    assert_eq!(month[0].amount_minor, -1);
    assert_eq!(month[0].currency, "USD");
    assert_eq!(month[0].category_id, None);
}

// ---------------------------------------------------------------------------------------------
// 10. Search and earlier versions
// ---------------------------------------------------------------------------------------------

#[test]
fn a_line_is_found_by_its_name_memo_category_and_account_and_by_its_earlier_words() {
    let w = world("search");
    let id = account(&w, "Vacation fund");
    let line = w.ok(
        "txn.add",
        json!({ "account_id": id, "posted_on": "2026-03-01", "amount": "10.00", "flow": "out",
                "title": "Quokka tours", "memo": "wombat entry", "category_id": "category:fun.entertainment" }),
    )["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    let now = |word: &str| {
        w.one::<i64>(
            "SELECT count(DISTINCT e.id) FROM search s JOIN entity e ON e.n = s.rowid
              WHERE search MATCH ?1 AND e.id = ?2",
            &[&format!("\"{word}\""), &line],
        )
    };
    let before = |word: &str| {
        w.one::<i64>(
            "SELECT count(DISTINCT e.id) FROM search_past t
              JOIN search_past_doc d ON d.rowid = t.rowid
              JOIN entity e ON e.n = d.entity_n
              WHERE search_past MATCH ?1 AND e.id = ?2",
            &[&format!("\"{word}\""), &line],
        )
    };
    assert_eq!(
        (
            now("quokka"),
            now("wombat"),
            now("entertainment"),
            now("vacation")
        ),
        (1, 1, 1, 1)
    );
    w.ok("txn.edit", json!({ "id": line, "memo": "numbat entry" }));
    w.ok(
        "entity.retitle",
        json!({ "id": line, "title": "Marsupial tours" }),
    );
    assert_eq!((now("wombat"), now("quokka"), now("numbat")), (0, 0, 1));
    assert_eq!(
        (before("wombat"), before("quokka")),
        (1, 1),
        "found in the version that said it"
    );
    // A trashed line is in no search of the present.
    w.ok("entity.trash", json!({ "id": line }));
    assert_eq!(now("numbat"), 0);
}

#[test]
fn a_hand_line_keeps_earlier_versions_and_a_confirmed_one_cannot_go_back_to_the_amount_before() {
    let w = world("versions");
    let id = account(&w, "Everyday");
    let line = hand(&w, &id, "2026-03-01", -4_000, "Dinner");
    w.ok(
        "txn.edit",
        json!({ "id": line, "amount": "42.50", "flow": "out", "memo": "with tip" }),
    );
    let versions = w.strings(
        "SELECT CAST(json_extract(state, '$.txn.amount_minor') AS TEXT) FROM revision WHERE entity_id = ?1 ORDER BY seq",
        &[&line],
    );
    assert_eq!(
        versions.last().map(String::as_str),
        Some("-4000"),
        "the state before the edit"
    );
    // The line's origin is not part of a version: restoring never undoes a confirm.
    assert_eq!(
        w.one::<i64>(
            "SELECT COUNT(*) FROM revision WHERE entity_id = ?1 AND json_extract(state, '$.txn.entered') IS NOT NULL",
            &[&line]
        ),
        0
    );
    let seq = w.one::<i64>(
        "SELECT MAX(seq) FROM revision WHERE entity_id = ?1",
        &[&line],
    );
    w.ok("history.restore_version", json!({ "id": line, "seq": seq }));
    assert_eq!(
        w.one::<i64>("SELECT amount_minor FROM txn WHERE id = ?1", &[&line]),
        -4_000
    );
    // Now a statement states it: the line is the bank's, and an earlier hand version of it cannot
    // put the amount back.
    import(&w, &id, &[("csv:d", "2026-03-02", -4_500, "RESTAURANT")]);
    let statement = stated(&w, "csv:d");
    w.ok(
        "txn.confirm_match",
        json!({ "hand_id": line, "statement_id": statement }),
    );
    let first = w.one::<i64>(
        "SELECT MIN(seq) FROM revision WHERE entity_id = ?1",
        &[&line],
    );
    let outcome = w.run(
        "history.restore_version",
        json!({ "id": line, "seq": first }),
    );
    assert_eq!(
        outcome.status,
        centraid_vault::CommandStatus::Failed,
        "{outcome:?}"
    );
    assert_eq!(
        w.one::<i64>("SELECT amount_minor FROM txn WHERE id = ?1", &[&line]),
        -4_500
    );
    w.ok("txn.edit", json!({ "id": line, "memo": "member memo" }));
    w.ok(
        "txn.split",
        json!({ "id": line, "splits": [
            { "category_id": "category:food.groceries", "amount": "25.00", "flow": "out"},
            { "category_id": "category:shopping.general", "amount": "20.00", "flow": "out"}
        ] }),
    );
    // A later memo edit has a prior version with the member's exact memo and split categories.
    w.ok("txn.edit", json!({ "id": line, "memo": "later words" }));
    let last = w.one::<i64>(
        "SELECT MAX(seq) FROM revision WHERE entity_id = ?1",
        &[&line],
    );
    w.ok(
        "history.restore_version",
        json!({ "id": line, "seq": last }),
    );
    assert_eq!(
        w.one::<Option<String>>("SELECT memo FROM txn WHERE id = ?1", &[&line])
            .as_deref(),
        Some("member memo"),
        "restore returns the known memo, not merely any value other than the edited text"
    );
    assert_eq!(
        parts(&w, &line),
        [
            ("category:food.groceries".to_owned(), -2_500),
            ("category:shopping.general".to_owned(), -2_000),
        ],
        "the exact member split is restored"
    );
}

#[test]
fn currency_schema_accepts_only_three_ascii_letters() {
    let w = World::new("currency-schema-ascii");
    let account = w.ok(
        "account.add",
        json!({ "title": "Currency test", "type": "checking", "currency": "USD" }),
    )["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    w.vault()
        .commit(|tx| {
            tx.connection().execute(
                "UPDATE account SET currency = 'GBP' WHERE id = ?1",
                [centraid_vault::id::parse_id_bytes(&account)?],
            )?;
            tx.connection()
                .execute("UPDATE vault SET currency = 'GBP' WHERE id = 1", [])?;
            Ok(())
        })
        .expect("a valid three-letter code is accepted by the schema");
    for invalid in ["ÉUR", "U$D"] {
        let result = w.vault().commit(|tx| {
            tx.connection().execute(
                "UPDATE account SET currency = ?1 WHERE id = ?2",
                rusqlite::params![invalid, centraid_vault::id::parse_id_bytes(&account)?],
            )?;
            Ok(())
        });
        assert!(result.is_err(), "the schema accepted {invalid:?}");
        let vault_result = w.vault().commit(|tx| {
            tx.connection()
                .execute("UPDATE vault SET currency = ?1 WHERE id = 1", [invalid])?;
            Ok(())
        });
        assert!(
            vault_result.is_err(),
            "the vault schema accepted {invalid:?}"
        );
    }
    assert_eq!(
        w.one::<String>("SELECT currency FROM account WHERE id = ?1", &[&account]),
        "GBP"
    );
}

#[test]
fn retitling_a_category_group_rekeys_its_children_and_undo_restores_the_live_tree() {
    let w = world("category-retitle-tree");
    let food = category(&w, "Review Group Alpha", None);
    let groceries = category(&w, "Review Child Alpha", Some(&food));
    assert_eq!(
        w.one::<String>("SELECT key FROM grouping WHERE id = ?1", &[&groceries]),
        "review group alpha.review child alpha"
    );

    let saved = w.ok(
        "entity.retitle",
        json!({ "id": food, "title": "Review Group Home", "expected_rev": 0 }),
    );
    assert_eq!(saved["title"], "Review Group Home");
    assert_eq!(saved["rev"], 1);
    assert_eq!(
        w.one::<String>("SELECT key FROM grouping WHERE id = ?1", &[&food]),
        "review group home"
    );
    assert_eq!(
        w.one::<String>("SELECT key FROM grouping WHERE id = ?1", &[&groceries]),
        "review group home.review child alpha"
    );

    let bills = category(&w, "Review Child Bills", Some(&food));
    assert_eq!(
        w.one::<String>("SELECT key FROM grouping WHERE id = ?1", &[&bills]),
        "review group home.review child bills"
    );

    w.ok("history.undo", json!({ "id": food }));
    assert_eq!(
        w.one::<String>("SELECT title FROM entity WHERE id = ?1", &[&food]),
        "Review Group Alpha"
    );
    assert_eq!(
        w.one::<String>("SELECT key FROM grouping WHERE id = ?1", &[&food]),
        "review group alpha"
    );
    assert_eq!(
        w.one::<String>("SELECT key FROM grouping WHERE id = ?1", &[&groceries]),
        "review group alpha.review child alpha"
    );
    assert_eq!(
        w.one::<String>("SELECT key FROM grouping WHERE id = ?1", &[&bills]),
        "review group alpha.review child bills"
    );
    assert_eq!(
        w.one::<i64>(
            "SELECT COUNT(*) FROM revision WHERE entity_id = ?1",
            &[&food]
        ),
        2,
        "rename and its inverse are each one revision of the stable group id"
    );
}

#[test]
fn category_retitle_refuses_sibling_key_collisions_and_stale_saves_without_writes() {
    let w = world("category-retitle-guard");
    let food = category(&w, "Review Group Alpha", None);
    let home = category(&w, "Review Group Beta", None);
    let groceries = category(&w, "Review Child Alpha", Some(&food));
    let home_bills = category(&w, "Review Child Beta", Some(&home));
    let stamp = w.stamp(&food);

    assert!(
        w.refused(
            "entity.retitle",
            json!({ "id": food, "title": "Review Group Beta", "expected_rev": 0 })
        )
        .contains("already a category"),
        "a group cannot take another category's key"
    );
    assert_eq!(w.stamp(&food), stamp);
    assert_eq!(
        w.one::<String>("SELECT key FROM grouping WHERE id = ?1", &[&groceries]),
        "review group alpha.review child alpha"
    );
    assert_eq!(
        w.one::<String>("SELECT key FROM grouping WHERE id = ?1", &[&home_bills]),
        "review group beta.review child beta"
    );
    assert_eq!(
        w.one::<i64>(
            "SELECT COUNT(*) FROM revision WHERE entity_id = ?1",
            &[&food]
        ),
        0
    );

    w.ok(
        "entity.retitle",
        json!({ "id": food, "title": "Review Group Market", "expected_rev": 0 }),
    );
    let held_stamp = w.stamp(&food);
    assert!(
        w.refused(
            "entity.retitle",
            json!({ "id": food, "title": "Review Group Shopping", "expected_rev": 0 })
        )
        .contains("changed somewhere else"),
        "a stale editor cannot rename the group"
    );
    assert_eq!(w.stamp(&food), held_stamp);
    assert_eq!(
        w.one::<String>("SELECT key FROM grouping WHERE id = ?1", &[&food]),
        "review group market"
    );
    assert_eq!(
        w.one::<String>("SELECT key FROM grouping WHERE id = ?1", &[&groceries]),
        "review group market.review child alpha"
    );
}

#[test]
fn rule_edit_checks_the_exact_opened_state_and_omitted_snapshots_remain_compatible() {
    let w = world("rule-edit-current");
    let category_id = category(&w, "Meals", None);
    let account_id = account(&w, "Rule account");
    let id = w.ok(
        "rule.add",
        json!({
            "match_mode": "contains",
            "match_text": "COFFEE",
            "min": "1.00",
            "max": "10.00",
            "account_id": account_id,
            "category_id": category_id,
            "display_name": "Cafe"
        }),
    )["id"]
        .as_str()
        .expect("rule id")
        .to_owned();
    let opened = rule_current(&w, &id);

    let edited = w.ok(
        "rule.edit",
        json!({
            "id": id,
            "match_text": "COFFEE SHOP",
            "expected_current": opened,
        }),
    );
    let current = rule_current(&w, &id);
    assert_eq!(
        edited["replaced"]["expected_current"], current,
        "the inverse guard names the exact state written by this edit"
    );
    assert_ne!(current["match_text"], opened["match_text"]);
    assert_eq!(current["min"], "1.00");
    assert_eq!(current["max"], "10.00");
    assert_eq!(current["account_id"], account_id);
    let stamp = w.one::<i64>("SELECT created_at FROM rule WHERE id=?1", &[&id]);
    let other_category = category(&w, "Travel", None);
    for field in [
        "match_mode",
        "account_id",
        "category_id",
        "display_name",
        "position",
    ] {
        let mut stale_snapshot = current.clone();
        let object = stale_snapshot.as_object_mut().expect("snapshot object");
        match field {
            "match_mode" => object.insert(field.to_owned(), json!("is")),
            "account_id" => object.insert(field.to_owned(), Value::Null),
            "category_id" => object.insert("category_id".to_owned(), json!(other_category)),
            "display_name" => object.insert("display_name".to_owned(), json!("Someone else")),
            "position" => object.insert(
                "position".to_owned(),
                json!(current["position"].as_f64().expect("position") + 1.0),
            ),
            _ => unreachable!(),
        };
        let stale = w.refused(
            "rule.edit",
            json!({
                "id": id,
                "display_name": "Old editor",
                "expected_current": stale_snapshot,
            }),
        );
        assert!(stale.contains("changed somewhere else"), "{field}: {stale}");
        assert_eq!(
            rule_current(&w, &id),
            current,
            "{field} mismatch wrote data"
        );
    }
    assert_eq!(
        w.one::<i64>("SELECT created_at FROM rule WHERE id = ?1", &[&id]),
        stamp
    );

    let mut malformed = current.clone();
    malformed
        .as_object_mut()
        .expect("snapshot object")
        .remove("position");
    let malformed_result = w.refused(
        "rule.edit",
        json!({ "id": id, "display_name": "Malformed", "expected_current": malformed }),
    );
    assert!(!malformed_result.is_empty());
    assert_eq!(rule_current(&w, &id), current);

    let current = rule_current(&w, &id);
    w.ok(
        "rule.edit",
        json!({
            "id": id,
            "display_name": null,
            "expected_current": current,
        }),
    );
    assert!(rule_current(&w, &id)["display_name"].is_null());
    w.ok(
        "rule.edit",
        json!({ "id": id, "match_text": "COFFEE HOUSE" }),
    );
    assert!(
        rule_current(&w, &id)["display_name"].is_null(),
        "an omitted nullable field stays cleared"
    );

    let before_undo = rule_current(&w, &id);
    let forward = w.ok(
        "rule.edit",
        json!({ "id": id, "match_text": "Undo probe", "expected_current": before_undo }),
    );
    let after_forward = rule_current(&w, &id);
    assert_eq!(
        forward["replaced"]["expected_current"], after_forward,
        "the saved inverse receipt is the complete post-write snapshot"
    );
    let mut inverse = forward["replaced"].clone();
    inverse["id"] = json!(id);
    w.ok("rule.edit", inverse);
    assert_eq!(
        rule_current(&w, &id),
        before_undo,
        "the returned guarded inverse restores the prior rule exactly"
    );
}

#[test]
fn d15_cross_app_rules_target_non_txn_entities_and_respect_enabled_flag() {
    let w = world("d15-cross-app-rules");
    let urgent_note = w.ok(
        "note.add",
        json!({ "title": "Tax Invoice 2026", "body": "..." }),
    )["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let other_note = w.ok(
        "note.add",
        json!({ "title": "Grocery ideas", "body": "..." }),
    )["id"]
        .as_str()
        .unwrap()
        .to_owned();

    let rule_id = w.ok(
        "rule.add",
        json!({
            "scope": "note",
            "match_mode": "contains",
            "match_text": "invoice",
            "action_json": { "star": true, "tag": "taxes" }
        }),
    )["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let disabled_rule = w.ok(
        "rule.add",
        json!({
            "scope": "note",
            "enabled": false,
            "match_mode": "contains",
            "match_text": "grocery",
            "action_json": { "star": true }
        }),
    )["id"]
        .as_str()
        .unwrap()
        .to_owned();

    let applied = w.ok("rule.apply", json!({ "scope": "note" }));
    assert_eq!(applied["matched"], 1);
    assert_eq!(applied["updated"], 1);
    assert!(
        w.one::<Option<i64>>(
            "SELECT starred_at FROM entity WHERE id = ?1",
            &[&urgent_note]
        )
        .is_some()
    );
    assert!(
        w.one::<Option<i64>>(
            "SELECT starred_at FROM entity WHERE id = ?1",
            &[&other_note]
        )
        .is_none()
    );
    assert_eq!(
        w.one::<i64>(
            "SELECT COUNT(*) FROM edge WHERE from_id = ?1 AND rel = 'tagged'",
            &[&urgent_note]
        ),
        1
    );

    // Non-txn rule cannot specify account_id or amount bounds.
    assert!(
        w.refused(
            "rule.add",
            json!({
                "scope": "note",
                "match_mode": "is",
                "match_text": "x",
                "min": "1.00",
                "action_json": { "star": true }
            })
        )
        .contains("transaction rules")
    );
    // Disabling an active rule or editing enabled flag works cleanly.
    w.ok("rule.edit", json!({ "id": rule_id, "enabled": false }));
    assert_eq!(w.ok("rule.apply", json!({ "scope": "note" }))["matched"], 0);
    w.ok("rule.edit", json!({ "id": disabled_rule, "enabled": true }));
    assert_eq!(w.ok("rule.apply", json!({ "scope": "note" }))["updated"], 1);
}

#[test]
fn check_number_and_value_date_are_validated_edited_and_confirmed_like_memo() {
    let w = world("check_number_and_value_date");
    let id = account(&w, "Everyday");

    assert!(
        w.refused(
            "txn.add",
            json!({
                "account_id": id,
                "posted_on": "2026-03-05",
                "value_date": "2026-02-30",
                "amount": "5.00", "flow": "out"
            })
        )
        .contains("real date")
    );

    let line_id = w.ok(
        "txn.add",
        json!({
            "account_id": id,
            "posted_on": "2026-03-05",
            "value_date": "2026-03-04",
            "amount": "12.00", "flow": "out",
            "title": "Rent",
            "check_number": " 1042 "
        }),
    )["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    assert_eq!(
        w.one::<Option<String>>("SELECT check_number FROM txn WHERE id = ?1", &[&line_id]),
        Some("1042".to_owned())
    );
    assert_eq!(
        w.one::<Option<String>>("SELECT value_date FROM txn WHERE id = ?1", &[&line_id]),
        Some("2026-03-04".to_owned())
    );

    let blank_check = w.ok(
        "txn.add",
        json!({
            "account_id": id,
            "posted_on": "2026-03-05",
            "amount": "3.00", "flow": "out",
            "title": "Cash",
            "check_number": "   "
        }),
    )["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    assert_eq!(
        w.one::<Option<String>>(
            "SELECT check_number FROM txn WHERE id = ?1",
            &[&blank_check]
        ),
        None
    );

    assert!(
        w.refused(
            "txn.edit",
            json!({ "id": line_id, "value_date": "2026-02-29" })
        )
        .contains("real date")
    );

    let noop = w.ok(
        "txn.edit",
        json!({ "id": line_id, "check_number": "1042", "value_date": "2026-03-04" }),
    );
    assert_eq!(noop["changed"], false);

    let updated = w.ok(
        "txn.edit",
        json!({ "id": line_id, "check_number": " 1043 ", "value_date": "2026-03-03" }),
    );
    assert_eq!(updated["changed"], true);
    assert_eq!(
        w.one::<Option<String>>("SELECT check_number FROM txn WHERE id = ?1", &[&line_id]),
        Some("1043".to_owned())
    );
    assert_eq!(
        w.one::<Option<String>>("SELECT value_date FROM txn WHERE id = ?1", &[&line_id]),
        Some("2026-03-03".to_owned())
    );

    let cleared = w.ok(
        "txn.edit",
        json!({ "id": line_id, "check_number": "", "value_date": null }),
    );
    assert_eq!(cleared["changed"], true);
    assert_eq!(
        w.one::<Option<String>>("SELECT check_number FROM txn WHERE id = ?1", &[&line_id]),
        None
    );
    assert_eq!(
        w.one::<Option<String>>("SELECT value_date FROM txn WHERE id = ?1", &[&line_id]),
        None
    );

    // confirm_match copies check_number and value_date from statement onto hand line only when missing.
    let hand_blank = w.ok(
        "txn.add",
        json!({
            "account_id": id,
            "posted_on": "2026-04-01",
            "amount": "25.00", "flow": "out",
            "title": "Hand blank"
        }),
    )["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    let hand_kept = w.ok(
        "txn.add",
        json!({
            "account_id": id,
            "posted_on": "2026-04-02",
            "value_date": "2026-04-01",
            "amount": "35.00", "flow": "out",
            "title": "Hand kept",
            "check_number": "777"
        }),
    )["id"]
        .as_str()
        .expect("an id")
        .to_owned();

    w.ok(
        "follow.statement",
        json!({
            "origin": { "ref": id, "label": "Everyday", "fills": id },
            "records": [
                {
                    "external_id": "csv:confirm-blank",
                    "fields": {
                        "title": "STMT BLANK",
                        "posted_on": "2026-04-01",
                        "value_date": "2026-03-31",
                        "amount": "25.00", "flow": "out",
                        "check_number": "501"
                    }
                },
                {
                    "external_id": "csv:confirm-kept",
                    "fields": {
                        "title": "STMT KEPT",
                        "posted_on": "2026-04-02",
                        "value_date": "2026-03-30",
                        "amount": "35.00", "flow": "out",
                        "check_number": "888"
                    }
                }
            ]
        }),
    );
    let stmt_blank = stated(&w, "csv:confirm-blank");
    let stmt_kept = stated(&w, "csv:confirm-kept");

    w.ok(
        "txn.confirm_match",
        json!({ "hand_id": hand_blank, "statement_id": stmt_blank }),
    );
    assert_eq!(
        w.one::<Option<String>>("SELECT check_number FROM txn WHERE id = ?1", &[&hand_blank]),
        Some("501".to_owned())
    );
    assert_eq!(
        w.one::<Option<String>>("SELECT value_date FROM txn WHERE id = ?1", &[&hand_blank]),
        Some("2026-03-31".to_owned())
    );

    w.ok(
        "txn.confirm_match",
        json!({ "hand_id": hand_kept, "statement_id": stmt_kept }),
    );
    assert_eq!(
        w.one::<Option<String>>("SELECT check_number FROM txn WHERE id = ?1", &[&hand_kept]),
        Some("777".to_owned())
    );
    assert_eq!(
        w.one::<Option<String>>("SELECT value_date FROM txn WHERE id = ?1", &[&hand_kept]),
        Some("2026-04-01".to_owned())
    );
}

#[test]
fn bounded_rules_keep_their_currency_and_batch_changes_share_an_operation() {
    let w = world("rules_by_currency");
    let usd = account_in(&w, "Dollar", "checking", "USD");
    let eur = account_in(&w, "Euro", "checking", "EUR");
    let a = hand(&w, &usd, "2026-03-01", -450, "Coffee");
    let b = hand(&w, &usd, "2026-03-02", -450, "Coffee");
    let c = hand(&w, &eur, "2026-03-02", -450, "Coffee");
    w.ok(
        "rule.add",
        json!({"match_mode":"contains","match_text":"coffee","min": "4.00",
        "max": "5.00","category_id":"category:food.dining"}),
    );
    assert_eq!(w.ok("rule.apply", json!({}))["recategorised"], 2);
    assert_eq!(parts(&w, &a)[0].0, "category:food.dining");
    assert_eq!(parts(&w, &b)[0].0, "category:food.dining");
    assert!(parts(&w, &c).is_empty());
    assert!(w.one::<bool>(
        "SELECT EXISTS(SELECT 1 FROM revision WHERE entity_id IN (?1,?2) AND operation_id IS NOT NULL
          GROUP BY operation_id HAVING count(DISTINCT entity_id)=2)", &[&a,&b]));
}

#[test]
fn deleting_a_category_leaves_its_transactions_whole_and_takes_its_budgets_and_rules() {
    let w = world("category_delete");
    let usd = account(&w, "Everyday");
    let books = category(&w, "Books", Some("category:fun"));
    let games = category(&w, "Games", Some("category:fun"));
    let whole = hand(&w, &usd, "2026-03-01", -450, "Corner Books");
    let split = hand(&w, &usd, "2026-03-02", -1_000, "Fair");
    let gone = hand(&w, &usd, "2026-03-03", -700, "Old Books");
    let other = hand(&w, &usd, "2026-03-04", -300, "Arcade");
    w.ok(
        "txn.categorize",
        json!({ "ids": [&whole, &gone], "category_id": books }),
    );
    w.ok(
        "txn.categorize",
        json!({ "ids": [&other], "category_id": games }),
    );
    w.ok(
        "txn.edit",
        json!({ "id": split, "splits": [
            { "category_id": books, "amount": "4.00", "flow": "out"},
            { "category_id": games, "amount": "6.00", "flow": "out"},
        ]}),
    );
    w.ok("entity.trash", json!({ "id": gone }));
    w.ok(
        "budget.set",
        json!({ "category_id": books, "month": "2026-03", "currency": "USD", "amount": "50.00"}),
    );
    w.ok(
        "rule.add",
        json!({ "match_mode": "contains", "match_text": "books", "category_id": books }),
    );

    let done = w.ok("category.delete", json!({ "id": books }));

    assert_eq!(done["unfiled"], 3, "{done}");
    for (id, amount) in [(&whole, -450_i64), (&split, -1_000), (&gone, -700)] {
        assert!(parts(&w, id).is_empty());
        assert_eq!(
            w.one::<i64>("SELECT amount_minor FROM txn WHERE id = ?1", &[id]),
            amount
        );
    }
    assert_eq!(parts(&w, &other), [(games.clone(), -300)]);
    assert_eq!(w.one::<i64>("SELECT count(*) FROM budget", &[]), 0);
    assert_eq!(w.one::<i64>("SELECT count(*) FROM rule", &[]), 0);
    assert_eq!(
        w.one::<i64>("SELECT count(*) FROM entity WHERE id = ?1", &[&books]),
        0
    );
    w.ok("entity.restore", json!({ "id": gone }));

    let refused = w.refused("category.delete", json!({ "id": "category:fun" }));
    assert_eq!(refused, "Delete the categories in this group first.");
}

#[test]
fn a_restored_payment_survives_its_accounts_permanent_deletion_attempts() {
    let w = world("restored_line");
    let id = account(&w, "Day to day");
    let kept = hand(&w, &id, "2026-03-05", -145, "Pear");
    let other = hand(&w, &id, "2026-03-05", -250, "Rice");
    w.ok("entity.trash", json!({"id": kept}));
    w.ok("entity.trash", json!({"id": id}));
    w.ok("entity.restore", json!({"id": kept}));
    let live = || {
        w.one::<i64>(
            "SELECT COUNT(*) FROM entity WHERE id = ?1 AND deleted_at IS NULL",
            &[&kept],
        )
    };
    assert_eq!(live(), 1);
    assert!(
        w.refused("entity.purge", json!({"id": id}))
            .contains("Restore")
    );
    let emptied = w.ok("entity.empty_trash", json!({}));
    assert_eq!(emptied["purged"], 1);
    assert_eq!(live(), 1);
    assert_eq!(
        w.one::<i64>("SELECT COUNT(*) FROM entity WHERE id = ?1", &[&other]),
        0
    );
    w.ok("entity.restore", json!({"id": id}));
    assert_eq!(live(), 1);
}

#[test]
fn automatic_cleanup_keeps_live_and_newly_retrashed_payments() {
    for retrash in [false, true] {
        let w = world("retrashing");
        let id = account(&w, "Day to day");
        let kept = hand(&w, &id, "2026-03-05", -145, "Pear");
        w.ok("entity.trash", json!({"id": id}));
        w.scratch.clock.advance_days(29);
        w.ok("entity.restore", json!({"id": kept}));
        if retrash {
            w.ok("entity.trash", json!({"id": kept}));
        }
        w.scratch.clock.advance_days(2);
        let emptied = w.ok("entity.empty_trash", json!({"due_only":true,"limit":1}));
        assert_eq!(emptied["more"], false, "no automatic retry loop");
        assert_eq!(
            w.ok("entity.empty_trash", json!({"due_only":true}))["purged"],
            0
        );
        assert_eq!(
            w.one::<i64>("SELECT COUNT(*) FROM entity WHERE id = ?1", &[&kept]),
            1
        );
        w.ok("entity.restore", json!({"id": id}));
        if retrash {
            w.ok("entity.restore", json!({"id": kept}));
        }
        w.ok("entity.trash", json!({"id": id}));
        w.ok("entity.purge", json!({"id": id}));
        assert_eq!(
            w.one::<i64>("SELECT COUNT(*) FROM entity WHERE id = ?1", &[&kept]),
            0
        );
    }
}

#[test]
fn goal_savings_are_undoable_and_scale_once_on_correcting_the_account_currency() {
    let w = world("goal-history");
    let account = account_in(&w, "Wallet", "checking", "USD");
    let goal=w.ok("goal.add",json!({"id":w.scratch.vault.ids().next(),"parent_id":account,"currency":"USD","title":"Paris","target": "250.00","monthly": "8.00","starting": "50.00"}))["id"].as_str().unwrap().to_owned();
    let entry = json!({"id":goal,"entry_id":w.scratch.vault.ids().next(),"day":"2026-10-23","amount": "20.00", "flow": "in"});
    w.ok("goal.record", entry.clone());
    let seq = w.one::<i64>("SELECT MAX(seq) FROM revision WHERE entity_id=?1", &[&goal]);
    w.ok("history.restore_version", json!({"id":goal,"seq":seq}));
    assert_eq!(
        w.one::<i64>("SELECT count(*) FROM goal_entry WHERE goal_id=?1", &[&goal]),
        0
    );
    w.ok("goal.record", entry);
    w.ok("account.edit", json!({"id":account,"currency":"JPY"}));
    for (sql, want) in [
        ("SELECT target_minor FROM goal WHERE id=?1", 250),
        ("SELECT starting_minor FROM goal WHERE id=?1", 50),
        ("SELECT monthly_minor FROM goal WHERE id=?1", 8),
        ("SELECT amount_minor FROM goal_entry WHERE goal_id=?1", 20),
    ] {
        assert_eq!(w.one::<i64>(sql, &[&goal]), want);
    }
}

#[test]
fn decimal_commands_use_the_account_unit_and_preserve_the_other_half_of_an_edit() {
    let w = world("decimal_edit");
    let dinars = account_in(&w, "Dinars", "cash", "KWD");
    let yen = account_in(&w, "Yen", "cash", "JPY");
    let receipt = w.ok(
        "txn.add",
        json!({
            "account_id": dinars, "posted_on": "2026-03-05",
            "amount": "12.345", "flow": "out", "original_currency":"JPY", "original_amount":"123",
            "category_id":"category:food.dining"
        }),
    );
    let id = receipt["id"].as_str().unwrap();
    let amount = || w.one::<i64>("SELECT amount_minor FROM txn WHERE id=?1", &[id]);
    let original = || w.one::<i64>("SELECT original_amount_minor FROM txn WHERE id=?1", &[id]);
    assert_eq!((amount(), original()), (-12_345, -123));
    w.ok("txn.edit", json!({"id":id,"amount":"12.777"}));
    assert_eq!((amount(), original()), (-12_777, -123));
    w.ok("txn.edit", json!({"id":id,"flow":"in"}));
    assert_eq!((amount(), original()), (12_777, 123));
    assert_eq!(parts(&w, id), [("category:food.dining".to_owned(), 12_777)]);
    for input in [
        json!({"id":id,"amount":"1.0001"}),
        json!({"id":id,"account_id":yen}),
        json!({"id":id,"amount":"-1","flow":"out"}),
        json!({"id":id,"amount":"9223372036854775.808","flow":"in"}),
        json!({"id":id,"original_amount":"12.3"}),
    ] {
        assert!(!w.refused("txn.edit", input).is_empty());
        assert_eq!((amount(), original()), (12_777, 123));
    }
    w.ok("txn.edit", json!({"id":id,"account_id":yen,"amount":"0"}));
    assert_eq!(amount(), 0);
    w.ok("txn.edit", json!({"id":id,"amount":"55","flow":"out"}));
    assert_eq!(amount(), -55);
}

#[test]
fn decimal_commands_reject_storage_names_and_require_direction_for_each_split() {
    let registry = centraid_vault::commands::Registry::with_system_commands().unwrap();
    let schema = registry.get("txn.add").unwrap().schema();
    let valid = json!({
        "account_id":"a","posted_on":"2026-02-03","amount":"1.00","flow":"out",
        "splits":[{"category_id":"c","amount":"1.00","flow":"out"}]
    });
    assert!(jsonschema::is_valid(schema, &valid));
    for (at, key, value) in [
        ("", "amount_minor", json!(-100)),
        ("", "amount", json!(1.0)),
        ("", "flow", json!("debit")),
        ("/splits/0", "amount_minor", json!(-100)),
        ("/splits/0", "flow", json!(true)),
    ] {
        let mut changed = valid.clone();
        changed.pointer_mut(at).unwrap()[key] = value;
        assert!(!jsonschema::is_valid(schema, &changed));
    }
    for at in ["", "/splits/0"] {
        let mut changed = valid.clone();
        changed
            .pointer_mut(at)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .remove("flow");
        assert!(!jsonschema::is_valid(schema, &changed));
    }
}

#[test]
fn decimal_commands_take_the_banks_amount_and_flow_as_independent_changes() {
    let w = world("statement_figures");
    let wallet = account(&w, "Everyday");
    import(&w, &wallet, &[GROCER]);
    let id = stated(&w, GROCER.0);
    w.ok("txn.edit", json!({"id":id,"amount":"4.03","flow":"in"}));
    let read = || read(&w, |db| follow::differences(db, &id));
    let amount = || w.one::<i64>("SELECT amount_minor FROM txn WHERE id=?1", &[&id]);
    let differences = read();
    assert_eq!(differences.len(), 2);
    assert_eq!(differences[0].field, "amount");
    assert_eq!(differences[0].stated, "42.50");
    assert_eq!(differences[1].field, "flow");
    assert_eq!(differences[1].stated, "out");
    assert!(
        !w.refused(
            "follow.take_stated",
            json!({"entity":id,"field":"amount_minor"})
        )
        .is_empty()
    );
    assert_eq!(amount(), 403);
    w.ok("follow.take_stated", json!({"entity":id,"field":"amount"}));
    assert_eq!(amount(), 4250);
    assert_eq!(read().len(), 1);
    w.ok("follow.take_stated", json!({"entity":id,"field":"flow"}));
    assert_eq!(amount(), -4250);
    assert!(read().is_empty());
}

#[test]
fn a_new_bank_amount_survives_as_evidence_without_unbalancing_a_linked_transfer() {
    let w = world("bank-transfer-amount");
    let from = account(&w, "Everyday");
    let to = account(&w, "Savings");
    import(&w, &from, &[GROCER]);
    let sent = stated(&w, GROCER.0);
    let received = hand(&w, &to, GROCER.1, -GROCER.2, "Received");
    w.ok("txn.link_transfer", json!({"id":sent,"other_id":received}));
    let changed = [(GROCER.0, "2026-03-03", -4500, GROCER.3)];
    for _ in 0..2 {
        import(&w, &from, &changed);
        assert_eq!(
            w.one::<i64>("SELECT amount_minor FROM txn WHERE id=?1", &[&sent]),
            GROCER.2
        );
        assert_eq!(
            w.one::<String>("SELECT posted_on FROM txn WHERE id=?1", &[&sent]),
            "2026-03-03"
        );
        let different = read(&w, |c| follow::differences(c, &sent));
        assert_eq!(different.len(), 1);
        assert_eq!(different[0].field, "amount");
        assert_eq!(different[0].stated, "45.00");
    }
    let take = json!({"entity":sent,"field":"amount"});
    assert!(
        w.refused("follow.take_stated", take.clone())
            .contains("equal amounts")
    );
    w.ok("txn.unlink_transfer", json!({"id":sent}));
    w.ok("follow.take_stated", take);
    assert_eq!(
        w.one::<i64>("SELECT amount_minor FROM txn WHERE id=?1", &[&sent]),
        -4500
    );
}

#[test]
fn decimal_commands_cannot_take_a_statement_across_a_transfer_or_an_existing_split() {
    let w = world("statement_protections");
    let wallet = account(&w, "Wallet");
    let savings = account(&w, "Savings");
    import(&w, &wallet, &[GROCER]);
    let id = stated(&w, GROCER.0);
    w.ok("txn.edit", json!({"id":id,"amount":"5.00","flow":"in"}));
    let other = hand(&w, &savings, GROCER.1, -500, "From savings");
    w.ok("txn.link_transfer", json!({"id":id,"other_id":other}));
    let take = |field: &str| w.refused("follow.take_stated", json!({"entity":id,"field":field}));
    assert!(take("flow").contains("unlink the transfer first"));
    w.ok("txn.unlink_transfer", json!({"id":id}));
    w.ok(
        "txn.split",
        json!({"id":id,"splits":[
            {"category_id":"category:food.dining","amount":"2.00","flow":"in"},
            {"category_id":"category:food.groceries","amount":"3.00","flow":"in"}
        ]}),
    );
    assert!(take("amount").contains("split"));
    assert_eq!(
        w.one::<i64>("SELECT amount_minor FROM txn WHERE id=?1", &[&id]),
        500
    );
    assert_eq!(parts(&w, &id).len(), 2);
}
