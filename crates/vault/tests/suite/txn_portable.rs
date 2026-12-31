//! Money as a spreadsheet file (#1185): `transaction.export_csv` writes RFC 4180 text a spreadsheet reads
//! back (quoted fields, doubled quotes, CRLF), amounts as plain decimals with the currency in its
//! own column, names the file for what it holds, leaves the trash out and writes nothing.

use crate::common;

use centraid_vault::commands::{Registry, money};
use centraid_vault::{Command, CommandStatus, Principal};
use serde_json::{Value, json};

struct World {
    scratch: common::Scratch,
    registry: Registry,
}

impl World {
    fn new() -> Self {
        Self {
            scratch: common::Scratch::founded("csv").expect("a vault"),
            registry: Registry::with_system_commands().expect("a registry"),
        }
    }

    fn with_blobs(seed: &str) -> Self {
        Self {
            scratch: common::Scratch::founded_with_blobs(seed).expect("a vault with blobs"),
            registry: Registry::with_system_commands().expect("a registry"),
        }
    }

    fn ok(&self, name: &str, input: Value) -> Value {
        let outcome = self
            .scratch
            .vault
            .execute(
                &self.registry,
                &Principal::owner("phone"),
                &Command::new(name, input),
            )
            .expect("runs");
        assert_eq!(
            outcome.status,
            CommandStatus::Executed,
            "{name}: {:?}",
            outcome.detail
        );
        outcome.output
    }

    fn id(&self, name: &str, input: Value) -> String {
        self.ok(name, input)["id"]
            .as_str()
            .expect("an id")
            .to_owned()
    }

    fn account(&self, title: &str, currency: &str) -> String {
        self.id(
            "account.add",
            json!({ "title": title, "type": "checking", "currency": currency }),
        )
    }

    /// One statement line; the transaction's id.
    fn line(&self, account: &str, external: &str, day: &str, amount: i64, words: &str) -> String {
        self.line_with(account, external, day, amount, words, json!({}))
    }

    fn line_with(
        &self,
        account: &str,
        external: &str,
        day: &str,
        amount: i64,
        words: &str,
        line: Value,
    ) -> String {
        let currency = self
            .scratch
            .vault
            .read(|connection| {
                Ok(connection.query_row(
                    "SELECT currency FROM account WHERE id = ?1",
                    [centraid_vault::id::parse_id_bytes(account)?],
                    common::first_column::<String>,
                )?)
            })
            .expect("the statement account's currency");
        self.ok(
            "follow.statement",
            json!({
                "origin": { "ref": account, "label": "Bank", "fills": account },
                "records": [{
                    "external_id": external,
                    "fields": { "title": words, "posted_on": day,
                                "amount": money::magnitude(amount, &currency), "flow": money::flow(amount),
                                "line": line }
                }],
            }),
        );
        self.scratch
            .vault
            .read(|c| {
                Ok(c.query_row(
                    "SELECT entity_id FROM source WHERE external_id = ?1",
                    [external],
                    common::first_column::<String>,
                )?)
            })
            .expect("a followed line")
    }

    fn file(&self, input: Value) -> (Value, String) {
        let out = self.ok("transaction.export_csv", input);
        let text = String::from_utf8(
            base64::Engine::decode(
                &base64::engine::general_purpose::STANDARD,
                out["content"].as_str().expect("content"),
            )
            .expect("base64"),
        )
        .expect("utf-8");
        (out, text)
    }

    fn ledger_json(&self, input: Value) -> (Value, Value) {
        let out = self.ok("transaction.export_json", input);
        let bytes = if let Some(path) = out["path"].as_str() {
            assert!(
                out.get("content").is_none(),
                "staged export omits base64 content"
            );
            std::fs::read(path).expect("staged ledger file")
        } else {
            base64::Engine::decode(
                &base64::engine::general_purpose::STANDARD,
                out["content"].as_str().expect("base64 content"),
            )
            .expect("base64")
        };
        let doc: Value = serde_json::from_slice(&bytes).expect("valid ledger JSON");
        (out, doc)
    }

    fn writes(&self) -> i64 {
        self.scratch
            .vault
            .read(|c| Ok(c.query_row("SELECT writes FROM vault", [], |r| r.get(0))?))
            .expect("a row")
    }
}

/// The records of a CSV file the way a spreadsheet reads it: CRLF between records, quotes
/// honoured (a doubled quote is one), a quoted field may hold commas and line breaks.
fn records(text: &str) -> Vec<Vec<String>> {
    assert!(text.ends_with("\r\n"), "every record ends in CRLF");
    let mut out = Vec::new();
    let mut row = Vec::new();
    let mut cell = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match (quoted, c) {
            (true, '"') if chars.peek() == Some(&'"') => {
                chars.next();
                cell.push('"');
            }
            (true, '"') => quoted = false,
            (true, other) => cell.push(other),
            (false, '"') => quoted = true,
            (false, ',') => row.push(std::mem::take(&mut cell)),
            (false, '\r') => {
                assert_eq!(chars.next(), Some('\n'), "a bare CR");
                row.push(std::mem::take(&mut cell));
                out.push(std::mem::take(&mut row));
            }
            (false, '\n') => panic!("a bare LF outside quotes"),
            (false, other) => cell.push(other),
        }
    }
    out
}

#[test]
fn a_header_then_one_row_per_transaction_with_plain_decimal_amounts() {
    let w = World::new();
    let usd = w.account("Everyday", "USD");
    let yen = w.account("Tokyo", "JPY");
    w.line(&usd, "a", "2026-03-02", -1234, "COFFEE");
    w.line(&usd, "b", "2026-03-01", 250_000, "PAYROLL");
    w.line(&usd, "c", "2026-03-03", -5, "FEE");
    w.line(&yen, "d", "2026-03-04", -1200, "RAMEN");
    let (out, text) = w.file(json!({ "day": "2026-12-23" }));
    assert_eq!(out["media_type"], "text/csv");
    assert_eq!(out["name"], "Money 2026-12-23.csv");
    assert_eq!(out["count"], 4);
    let rows = records(&text);
    assert_eq!(
        rows[0],
        [
            "Date",
            "Value date",
            "Account",
            "Payee",
            "Description",
            "Category",
            "Amount",
            "Currency",
            "Status",
            "Memo",
            "Check number",
            "Original amount",
            "Original currency",
            "Entered"
        ]
    );
    assert_eq!(rows.len(), 5);
    assert!(rows.iter().all(|r| r.len() == 14));
    let by_payee = |payee: &str| rows.iter().find(|r| r[3] == payee).expect("a row").clone();
    assert_eq!(by_payee("COFFEE")[6], "-12.34");
    assert_eq!(by_payee("COFFEE")[7], "USD");
    assert_eq!(by_payee("COFFEE")[0], "2026-03-02");
    assert_eq!(by_payee("COFFEE")[2], "Everyday");
    assert_eq!(by_payee("COFFEE")[8], "posted");
    assert_eq!(by_payee("PAYROLL")[6], "2500.00");
    assert_eq!(by_payee("FEE")[6], "-0.05");
    assert_eq!(by_payee("RAMEN")[6], "-1200");
    assert_eq!(by_payee("RAMEN")[7], "JPY");
    let (_, data) = w.ledger_json(json!({}));
    let line = data["transactions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["account_id"] == yen)
        .expect("yen line");
    assert_eq!(line["amount"], "1200");
    assert_eq!(line["flow"], "out");
    // Oldest first, as a statement reads.
    assert_eq!(rows[1][3], "PAYROLL");
}

#[test]
fn commas_quotes_and_line_breaks_are_quoted_and_survive_a_round_trip() {
    let w = World::new();
    let account = w.account("Joint, \"main\"", "USD");
    w.line_with(
        &account,
        "q",
        "2026-04-01",
        -4200,
        "Cafe \"Uno\", Main St",
        json!({ "memo": "table for two\nlate bill, paid", "check_number": 1042 }),
    );
    let (_, text) = w.file(json!({}));
    assert!(text.contains("\"Cafe \"\"Uno\"\", Main St\""));
    assert!(text.contains("\"Joint, \"\"main\"\"\""));
    assert!(!text.replace("\r\n", "").contains('\r'));
    let rows = records(&text);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1][2], "Joint, \"main\"");
    assert_eq!(rows[1][3], "Cafe \"Uno\", Main St");
    assert_eq!(rows[1][9], "table for two\nlate bill, paid");
    assert_eq!(rows[1][10], "1042");
}

#[test]
fn the_members_name_is_the_payee_and_the_banks_words_stay_and_a_category_is_named() {
    let w = World::new();
    let account = w.account("Everyday", "USD");
    let line = w.line(&account, "n", "2026-05-05", -900, "SQ *BLUE BOTTLE 123");
    w.ok(
        "entity.retitle",
        json!({ "id": line, "title": "Blue Bottle" }),
    );
    let category = w.id("category.add", json!({ "title": "Coffee" }));
    w.ok(
        "transaction.categorize",
        json!({ "ids": [line], "category_id": category }),
    );
    let (_, text) = w.file(json!({}));
    let rows = records(&text);
    assert_eq!(rows[1][3], "Blue Bottle");
    assert_eq!(rows[1][4], "SQ *BLUE BOTTLE 123");
    assert_eq!(rows[1][5], "Coffee");
}

#[test]
fn a_trashed_transaction_is_not_in_the_file_and_the_count_says_so() {
    let w = World::new();
    let account = w.account("Everyday", "USD");
    w.line(&account, "k", "2026-06-01", -100, "KEEP");
    let gone = w.line(&account, "g", "2026-06-02", -200, "GONE");
    w.ok("entity.trash", json!({ "id": gone }));
    let (out, text) = w.file(json!({}));
    assert_eq!(out["count"], 1);
    assert!(text.contains("KEEP") && !text.contains("GONE"));
    let (out, _) = w.file(json!({ "transaction_id": gone }));
    assert_eq!(out["count"], 0);
}

#[test]
fn a_hand_line_a_split_and_a_foreign_purchase_are_written_with_where_they_came_from() {
    let w = World::new();
    let account = w.account("Everyday", "USD");
    w.line(&account, "k", "2026-06-01", -100, "BANK LINE");
    let split = w.id(
        "transaction.add",
        json!({ "account_id": account, "posted_on": "2026-06-02", "amount": "10.00", "flow": "out",
                "title": "Costco", "memo": "big shop, \"bulk\"",
                "splits": [
                    { "category_id": "category:food.groceries", "amount": "7.00", "flow": "out"},
                    { "category_id": "category:shopping.general", "amount": "3.00", "flow": "out"} ],
                "original_amount": "9.00", "original_currency": "EUR" }),
    );
    let (_, text) = w.file(json!({}));
    let rows = records(&text);
    let bank = rows.iter().find(|r| r[3] == "BANK LINE").expect("a row");
    assert_eq!(bank[13], "statement");
    let row = rows.iter().find(|r| r[3] == "Costco").expect("a row");
    assert_eq!(row[5], "Food: Groceries; Shopping: Clothes and household");
    assert_eq!(row[6], "-10.00");
    assert_eq!(row[9], "big shop, \"bulk\"");
    assert_eq!(
        (row[11].as_str(), row[12].as_str(), row[13].as_str()),
        ("-9.00", "EUR", "hand")
    );
    // A trashed line is not in the file, a restored one is again.
    w.ok("entity.trash", json!({ "id": split }));
    assert_eq!(w.file(json!({})).0["count"], 1);
    w.ok("entity.restore", json!({ "id": split }));
    assert_eq!(w.file(json!({})).0["count"], 2);
}

#[test]
fn one_account_is_its_own_file_named_for_it() {
    let w = World::new();
    let one = w.account("Everyday", "USD");
    let two = w.account("Savings", "USD");
    w.line(&one, "e", "2026-07-01", -100, "IN ONE");
    w.line(&two, "s", "2026-07-02", -200, "IN TWO");
    let (out, text) = w.file(json!({ "account_id": two }));
    assert_eq!(out["name"], "Savings transactions.csv");
    assert_eq!(out["count"], 1);
    assert!(text.contains("IN TWO") && !text.contains("IN ONE"));
}

#[test]
fn one_transaction_is_named_for_its_payee_and_day_and_writes_nothing() {
    let w = World::new();
    let account = w.account("Everyday", "USD");
    w.line(&account, "x", "2026-08-01", -100, "OTHER");
    let line = w.line(&account, "y", "2026-08-09", -2599, "Bookshop / Main");
    let before = w.writes();
    let (out, text) = w.file(json!({ "transaction_id": line }));
    assert_eq!(out["name"], "Bookshop - Main 2026-08-09.csv");
    assert_eq!(out["count"], 1);
    let rows = records(&text);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1][6], "-25.99");
    assert!(!text.contains("OTHER"));
    assert_eq!(w.writes(), before, "an export writes nothing");
}

#[test]
fn value_date_check_number_and_category_hierarchy_export_cleanly() {
    let w = World::new();
    let account = w.account("Everyday", "USD");
    let top = w.id("category.add", json!({ "title": "Misc" }));
    let nested = w.id(
        "category.add",
        json!({ "title": "Specialty", "parent_id": top }),
    );
    w.id(
        "transaction.add",
        json!({
            "account_id": account,
            "posted_on": "2026-09-02",
            "value_date": "2026-09-01",
            "amount": "45.00", "flow": "out",
            "title": "Landlord",
            "check_number": "1088",
            "splits": [
                { "category_id": nested, "amount": "30.00", "flow": "out"},
                { "category_id": top, "amount": "15.00", "flow": "out"}
            ]
        }),
    );
    let (_, text) = w.file(json!({}));
    let rows = records(&text);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1][0], "2026-09-02");
    assert_eq!(rows[1][1], "2026-09-01");
    assert_eq!(rows[1][5], "Misc: Specialty; Misc");
    assert_eq!(rows[1][10], "1088");
}

#[test]
fn export_json_full_ledger_exports_all_money_structures_to_staged_file() {
    let w = World::with_blobs("money-json-full");

    let checking = w.id(
        "account.add",
        json!({
            "title": "Everyday Checking",
            "type": "checking",
            "currency": "USD",
            "opening": "500.00",
            "opening_on": "2026-01-01",
            "on_budget": true,
            "external_ref": "ACCT-001"
        }),
    );
    w.ok(
        "account.remember_layout",
        json!({
            "id": checking,
            "layout": {
                "header_fingerprint": "date,desc,amount",
                "delimiter": ",",
                "date_order": "ymd",
                "sign_mode": "signed",
                "date_col": 0,
                "desc_col": 1,
                "amount_col": 2
            }
        }),
    );
    let savings = w.id(
        "account.add",
        json!({
            "title": "Euro Savings",
            "type": "savings",
            "currency": "EUR",
            "opening": "0.00",
            "on_budget": false
        }),
    );
    let archived_acct = w.id(
        "account.add",
        json!({ "title": "Old Card", "type": "credit_card", "currency": "USD" }),
    );
    w.ok(
        "flag.set",
        json!({ "id": archived_acct, "flag": "archived" }),
    );

    let travel_group = w.id("category.add", json!({ "title": "Travel" }));
    let flights_cat = w.id(
        "category.add",
        json!({ "title": "Flights", "parent_id": travel_group }),
    );

    w.ok(
        "budget.set",
        json!({
            "month": "2026-03",
            "category_id": travel_group,
            "currency": "USD",
            "amount": "1000.00",
            "carry": true
        }),
    );
    w.ok(
        "budget.set",
        json!({
            "month": "2026-03",
            "category_id": travel_group,
            "currency": "EUR",
            "amount": "500.00",
            "carry": false
        }),
    );

    w.ok(
        "checkpoint.add",
        json!({ "account_id": checking, "day": "2026-03-31", "balance": "425.00"}),
    );

    let txn_rule = w.id(
        "rule.add",
        json!({
            "scope": "transaction",
            "enabled": true,
            "match_mode": "contains",
            "match_text": "COFFEE",
            "min": "1.00",
            "max": "50.00",
            "account_id": checking,
            "category_id": "category:food.dining",
            "display_name": "Coffee Shop",
            "action_json": { "tag": "caffeine" },
            "position": 1.5
        }),
    );
    w.id(
        "rule.add",
        json!({
            "scope": "note",
            "match_mode": "contains",
            "match_text": "DRAFT",
            "action_json": { "tag": "wip" }
        }),
    );

    let stmt_txn = w.line_with(
        &checking,
        "stmt-1",
        "2026-03-10",
        -450,
        "SQ *BLUE BOTTLE 123",
        json!({ "memo": "morning latte", "check_number": 901 }),
    );
    w.ok(
        "entity.retitle",
        json!({ "id": stmt_txn, "title": "Blue Bottle" }),
    );

    let split_txn = w.id(
        "transaction.add",
        json!({
            "account_id": checking,
            "posted_on": "2026-03-15",
            "value_date": "2026-03-14",
            "amount": "120.00", "flow": "out",
            "title": "Airline & Hotel",
            "memo": "conference trip",
            "check_number": "1088",
            "original_amount": "110.00",
            "original_currency": "EUR",
            "arrived_via": "csv",
            "arrived_label": "bank.csv",
            "splits": [
                { "category_id": flights_cat, "amount": "80.00", "flow": "out", "memo": "ticket" },
                { "category_id": travel_group, "amount": "40.00", "flow": "out"}
            ]
        }),
    );
    w.ok("tag.add", json!({ "id": split_txn, "label": "work" }));
    w.ok("tag.add", json!({ "id": split_txn, "label": "tax" }));

    let out_leg = w.id(
        "transaction.add",
        json!({
            "account_id": checking,
            "posted_on": "2026-03-20",
            "amount": "100.00", "flow": "out",
            "title": "Transfer out"
        }),
    );
    let in_leg = w.id(
        "transaction.add",
        json!({
            "account_id": savings,
            "posted_on": "2026-03-20",
            "amount": "92.00", "flow": "in",
            "title": "Transfer in"
        }),
    );
    w.ok(
        "transaction.link_transfer",
        json!({ "id": out_leg, "other_id": in_leg }),
    );

    let before = w.writes();
    let (out, doc) = w.ledger_json(json!({}));
    assert_eq!(w.writes(), before, "export writes nothing");
    assert_eq!(out["name"], "money-ledger.json");
    assert_eq!(out["media_type"], "application/json");
    assert_eq!(out["count"], 4);
    assert!(
        out["path"]
            .as_str()
            .is_some_and(|p| p.ends_with("money-ledger.json"))
    );

    assert_eq!(doc["schema"], "centraid.money.v1");
    assert_eq!(doc["version"], 1);
    assert!(doc["exported_at"].as_str().is_some_and(|s| !s.is_empty()));
    assert_eq!(doc["vault_currency"], "USD");

    let accounts = doc["accounts"].as_array().expect("accounts");
    assert_eq!(accounts.len(), 3);
    let chk = accounts
        .iter()
        .find(|a| a["id"] == checking)
        .expect("checking account");
    assert_eq!(chk["title"], "Everyday Checking");
    assert_eq!(chk["type"], "checking");
    assert_eq!(chk["currency"], "USD");
    assert_eq!(chk["opening"], "500.00");
    assert_eq!(chk["opening_on"], "2026-01-01");
    assert_eq!(chk["on_budget"], true);
    assert_eq!(chk["archived_at"], Value::Null);
    assert_eq!(chk["deleted_at"], Value::Null);
    assert_eq!(chk["statement"]["ref"], "ACCT-001");
    assert_eq!(
        chk["statement"]["config"]["header_fingerprint"],
        "date,desc,amount"
    );
    let sav = accounts
        .iter()
        .find(|a| a["id"] == savings)
        .expect("savings account");
    assert_eq!(sav["on_budget"], false);
    assert_eq!(sav["statement"], Value::Null);
    let arch = accounts
        .iter()
        .find(|a| a["id"] == archived_acct)
        .expect("archived account");
    assert!(arch["archived_at"].as_str().is_some());

    let categories = doc["categories"].as_array().expect("categories");
    let cat_group = categories
        .iter()
        .find(|c| c["id"] == travel_group)
        .expect("travel group");
    assert_eq!(cat_group["key"], "travel");
    assert_eq!(cat_group["parent_id"], Value::Null);
    let cat_child = categories
        .iter()
        .find(|c| c["id"] == flights_cat)
        .expect("flights child");
    assert_eq!(cat_child["key"], "travel.flights");
    assert_eq!(cat_child["parent_id"], travel_group);
    assert!(
        categories
            .iter()
            .any(|c| c["id"] == "category:food.groceries")
    );

    let budgets = doc["budgets"].as_array().expect("budgets");
    assert_eq!(budgets.len(), 2);
    assert!(budgets.iter().any(|b| {
        b["category_id"] == travel_group
            && b["month"] == "2026-03"
            && b["currency"] == "USD"
            && b["amount"] == "1000.00"
            && b["carry"] == true
    }));
    assert!(budgets.iter().any(|b| {
        b["category_id"] == travel_group
            && b["month"] == "2026-03"
            && b["currency"] == "EUR"
            && b["amount"] == "500.00"
            && b["carry"] == false
    }));

    let checkpoints = doc["checkpoints"].as_array().expect("checkpoints");
    assert_eq!(checkpoints.len(), 1);
    assert_eq!(checkpoints[0]["account_id"], checking);
    assert_eq!(checkpoints[0]["day"], "2026-03-31");
    assert_eq!(checkpoints[0]["balance"], "425.00");

    let rules = doc["rules"].as_array().expect("rules");
    assert_eq!(rules.len(), 1);
    assert_eq!(rules[0]["id"], txn_rule);
    assert_eq!(rules[0]["scope"], "transaction");
    assert_eq!(rules[0]["enabled"], true);
    assert_eq!(rules[0]["match_mode"], "contains");
    assert_eq!(rules[0]["match_text"], "COFFEE");
    assert_eq!(rules[0]["min"], "1.00");
    assert_eq!(rules[0]["max"], "50.00");
    assert_eq!(rules[0]["amount_currency"], "USD");
    assert_eq!(rules[0]["account_id"], checking);
    assert_eq!(rules[0]["category_id"], "category:food.dining");
    assert_eq!(rules[0]["display_name"], "Coffee Shop");
    assert_eq!(rules[0]["action_json"], json!({ "tag": "caffeine" }));
    assert_eq!(rules[0]["position"], 1.5);

    let txns = doc["transactions"].as_array().expect("transactions");
    assert_eq!(txns.len(), 4);
    let stmt = txns
        .iter()
        .find(|t| t["id"] == stmt_txn)
        .expect("statement txn");
    assert_eq!(stmt["payee"], "Blue Bottle");
    assert_eq!(stmt["stated_description"], "SQ *BLUE BOTTLE 123");
    assert_eq!(stmt["entered"], "statement");
    assert_eq!(stmt["memo"], "morning latte");
    assert_eq!(stmt["check_number"], "901");

    let split = txns
        .iter()
        .find(|t| t["id"] == split_txn)
        .expect("split txn");
    assert_eq!(split["account_id"], checking);
    assert_eq!(split["posted_on"], "2026-03-15");
    assert_eq!(split["value_date"], "2026-03-14");
    assert_eq!(split["payee"], "Airline & Hotel");
    assert_eq!(split["stated_description"], Value::Null);
    assert_eq!(split["amount"], "120.00");
    assert_eq!(split["flow"], "out");
    assert_eq!(split["currency"], "USD");
    assert_eq!(split["status"], "posted");
    assert_eq!(split["entered"], "hand");
    assert_eq!(split["memo"], "conference trip");
    assert_eq!(split["check_number"], "1088");
    assert_eq!(split["original_amount"], "110.00");
    assert_eq!(split["original_currency"], "EUR");
    assert_eq!(split["arrived_via"], "csv");
    assert_eq!(split["arrived_label"], "bank.csv");
    assert_eq!(split["deleted_at"], Value::Null);
    assert_eq!(split["tags"], json!(["tax", "work"]));
    assert_eq!(
        split["splits"],
        json!([
            { "position": 1.0, "category_id": flights_cat, "amount": "80.00", "flow": "out", "memo": "ticket" },
            { "position": 2.0, "category_id": travel_group, "amount": "40.00", "flow": "out", "memo": null }
        ])
    );

    let transfers = doc["transfers"].as_array().expect("transfers");
    assert_eq!(
        transfers,
        &vec![json!({ "outflow_id": out_leg, "inflow_id": in_leg })]
    );
}

#[test]
fn export_json_filters_by_account_includes_trashed_and_falls_back_to_base64() {
    let w = World::new();
    let one = w.account("One", "USD");
    let two = w.account("Two", "USD");
    let trashed_acct = w.account("Closed", "USD");

    w.ok(
        "checkpoint.add",
        json!({ "account_id": one, "day": "2026-04-01", "balance": "10.00"}),
    );
    w.ok(
        "checkpoint.add",
        json!({ "account_id": two, "day": "2026-04-01", "balance": "20.00"}),
    );
    w.ok(
        "checkpoint.add",
        json!({ "account_id": trashed_acct, "day": "2026-04-01", "balance": "30.00"}),
    );

    let global_rule = w.id(
        "rule.add",
        json!({ "match_mode": "contains", "match_text": "GLOBAL", "category_id": "category:food.dining" }),
    );
    let one_rule = w.id(
        "rule.add",
        json!({ "match_mode": "contains", "match_text": "ONE", "account_id": one, "category_id": "category:food.dining" }),
    );
    let two_rule = w.id(
        "rule.add",
        json!({ "match_mode": "contains", "match_text": "TWO", "account_id": two, "category_id": "category:food.dining" }),
    );

    let keep_one = w.line(&one, "k1", "2026-04-02", -500, "KEEP ONE");
    let trash_one = w.line(&one, "t1", "2026-04-03", -600, "TRASH ONE");
    let keep_two = w.line(&two, "k2", "2026-04-04", 500, "KEEP TWO");
    let in_trashed_acct = w.line(&trashed_acct, "ta", "2026-04-05", -700, "IN TRASHED ACCT");

    w.ok(
        "transaction.link_transfer",
        json!({ "id": keep_one, "other_id": keep_two }),
    );
    w.ok("entity.trash", json!({ "id": trash_one }));
    w.ok("entity.trash", json!({ "id": trashed_acct }));

    // Without staging_dir, returns base64 content; defaults exclude trashed rows.
    let (out, doc) = w.ledger_json(json!({}));
    assert!(out.get("path").is_none());
    assert!(out["content"].as_str().is_some());
    assert_eq!(out["count"], 2);
    assert_eq!(doc["accounts"].as_array().expect("accounts").len(), 2);
    assert_eq!(doc["checkpoints"].as_array().expect("checkpoints").len(), 2);
    assert_eq!(
        doc["transactions"].as_array().expect("transactions").len(),
        2
    );
    assert_eq!(doc["transfers"].as_array().expect("transfers").len(), 1);

    // Filtering by account_id scopes accounts, checkpoints, rules, transactions, and transfers.
    let (out_one, doc_one) = w.ledger_json(json!({ "account_id": one }));
    assert_eq!(out_one["count"], 1);
    let accts_one = doc_one["accounts"].as_array().expect("accounts");
    assert_eq!(accts_one.len(), 1);
    assert_eq!(accts_one[0]["id"], one);
    let cps_one = doc_one["checkpoints"].as_array().expect("checkpoints");
    assert_eq!(cps_one.len(), 1);
    assert_eq!(cps_one[0]["account_id"], one);
    let rule_ids: Vec<&str> = doc_one["rules"]
        .as_array()
        .expect("rules")
        .iter()
        .map(|r| r["id"].as_str().expect("id"))
        .collect();
    assert!(rule_ids.contains(&global_rule.as_str()));
    assert!(rule_ids.contains(&one_rule.as_str()));
    assert!(!rule_ids.contains(&two_rule.as_str()));
    let txns_one = doc_one["transactions"].as_array().expect("transactions");
    assert_eq!(txns_one.len(), 1);
    assert_eq!(txns_one[0]["id"], keep_one);
    assert_eq!(doc_one["transfers"].as_array().expect("transfers").len(), 1);

    // include_trashed brings back trashed transactions and trashed accounts with deleted_at set.
    let (out_all, doc_all) = w.ledger_json(json!({ "include_trashed": true }));
    assert_eq!(out_all["count"], 4);
    let trashed_acct_row = doc_all["accounts"]
        .as_array()
        .expect("accounts")
        .iter()
        .find(|a| a["id"] == trashed_acct)
        .expect("trashed account");
    assert!(trashed_acct_row["deleted_at"].as_str().is_some());
    let trashed_txn_row = doc_all["transactions"]
        .as_array()
        .expect("transactions")
        .iter()
        .find(|t| t["id"] == trash_one)
        .expect("trashed txn");
    assert!(trashed_txn_row["deleted_at"].as_str().is_some());
    assert!(
        doc_all["transactions"]
            .as_array()
            .expect("transactions")
            .iter()
            .any(|t| t["id"] == in_trashed_acct)
    );
}

#[test]
fn goal_data_round_trips_through_actions_and_account_filters_without_duplicate_payments() {
    let w = World::new();
    let account = w.account("Everyday", "USD");
    let other = w.account("Savings", "USD");
    let goal=w.id("goal.add",json!({"id":w.scratch.vault.ids().next(),"account_id":account,"currency":"USD","title":"Bike","target": "60.00","starting": "10.00","monthly": "2.00","by_day":"2027-03-31"}));
    for (day, amount) in [("2026-12-01", 100), ("2026-12-14", -75)] {
        w.ok("goal.record",json!({"id":goal,"entry_id":w.scratch.vault.ids().next(),"day":day,"amount": centraid_vault::commands::money::magnitude(amount, "USD"), "flow": centraid_vault::commands::money::flow(amount)}));
    }
    let (_, data) = w.ledger_json(json!({"account_id":account}));
    assert_eq!(data["goals"][0]["target"], "60.00");
    assert_eq!(data["goal_entries"][1]["amount"], "0.75");
    assert_eq!(data["goal_entries"][1]["flow"], "out");
    assert_eq!(data["goal_entries"].as_array().unwrap().len(), 2);
    let (_, empty) = w.ledger_json(json!({"account_id":other}));
    assert_eq!(empty["goals"], json!([]));
    assert_eq!(empty["goal_entries"], json!([]));
    let copy = World::with_blobs("goal-destination");
    copy.ok(
        "account.add",
        json!({"id":account,"title":"Everyday","currency":"USD","type":"checking"}),
    );
    copy.ok("goal.add", data["goals"][0].clone());
    for entry in data["goal_entries"].as_array().unwrap() {
        copy.ok("goal.record", entry.clone());
    }
    let (_, restored) = copy.ledger_json(json!({}));
    assert_eq!(data["goals"], restored["goals"]);
    assert_eq!(data["goal_entries"], restored["goal_entries"]);
    w.ok("entity.trash", json!({"id":goal}));
    let (_, hidden) = w.ledger_json(json!({}));
    assert_eq!(hidden["goal_entries"], json!([]));
    assert_eq!(hidden["goals"], json!([]));
}
