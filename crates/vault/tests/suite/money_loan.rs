use crate::common::world::World;
use base64::Engine as _;
use centraid_vault::commands::{loan::INTEREST, money::balance_on};
use centraid_vault::{Command, CommandStatus, Principal, action_key::KeyMark};
use serde_json::{Value, json};

fn accounts(w: &World) -> (String, String) {
    let paying = w.ok(
        "account.add",
        json!({"title":"HDFC Savings","type":"savings","currency":"INR"}),
    );
    let loan = w.ok(
        "account.add",
        json!({
            "title":"Car loan","type":"loan","currency":"INR","opening_on":"2025-12-24",
            "opening_owed":true,"opening": "840000.00"
        }),
    );
    (
        loan["id"].as_str().unwrap().to_owned(),
        paying["id"].as_str().unwrap().to_owned(),
    )
}

fn revision(w: &World, id: &str) -> i64 {
    w.one("SELECT edit_version FROM entity WHERE id=?1", &[id])
}

fn terms(payer: &str) -> Value {
    json!({"first": "1200000.00","annual_rate_bps":850,"payment": "17200.00",
           "payment_day":5,"paying_account_id":payer})
}

fn setup(w: &World, loan: &str, payer: &str) -> i64 {
    let saved = w.ok(
        "account.set_loan",
        json!({"id":loan,"expected_rev":revision(w,loan),"terms":terms(payer)}),
    );
    assert_eq!(saved["rev"], revision(w, loan));
    saved["rev"].as_i64().unwrap()
}

fn pay(loan: &str, rev: i64) -> Value {
    json!({"id":loan,"expected_rev":rev,"posted_on":"2026-01-05","expected_owed": "840000.00"})
}

fn amount(w: &World, id: &str) -> i64 {
    w.vault()
        .read(|db| balance_on(db, id, "2026-01-31"))
        .unwrap()
        .unwrap()
}

fn ledger(w: &World) -> Value {
    let data = w.ok("transaction.export_json", json!({}));
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data["content"].as_str().unwrap())
        .unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

#[test]
fn loan_terms_validate_the_debt_and_accounts_and_restore_through_one_account_revision() {
    let w = World::new("loan-terms");
    let (id, payer) = accounts(&w);
    let previous = revision(&w, &id);
    let usd = w.ok(
        "account.add",
        json!({"title":"Dollars","currency":"USD","type":"checking"}),
    );
    for (name, value) in [
        ("first", json!("0.00")),
        ("annual_rate_bps", json!(-1)),
        ("payment", json!("0.00")),
        ("payment_day", json!(0)),
        ("payment_day", json!(32)),
        ("paying_account_id", json!(id)),
        ("paying_account_id", usd["id"].clone()),
    ] {
        let mut input = terms(&payer);
        input[name] = value;
        w.refused(
            "account.set_loan",
            json!({"id":id,"expected_rev":previous,"terms":input}),
        );
    }
    let mut small = terms(&payer);
    small["payment"] = json!("5950.00");
    let reason = w.refused(
        "account.set_loan",
        json!({"id":id,"expected_rev":previous,"terms":small}),
    );
    assert!(reason.contains("interest"), "{reason}");
    w.refused(
        "account.set_loan",
        json!({"id":payer,"expected_rev":revision(&w,&payer),"terms":terms(&id)}),
    );
    assert_eq!(revision(&w, &id), previous);
    let rev = setup(&w, &id, &payer);
    assert!(rev > previous);
    w.refused(
        "account.set_loan",
        json!({"id":id,"expected_rev":previous,"clear":true}),
    );
    w.refused("account.edit", json!({"id":id,"type":"checking"}));
    w.refused("account.edit", json!({"id":id,"currency":"USD"}));
    w.refused("account.edit", json!({"id":payer,"currency":"USD"}));
    w.ok("history.undo", json!({"id":id}));
    assert_eq!(
        w.one::<i64>(
            "SELECT loan_first_minor IS NULL AND loan_paying_id IS NULL FROM account WHERE id=?1",
            &[&id]
        ),
        1
    );
    w.ok("account.edit", json!({"id":payer,"currency":"USD"}));
    assert_eq!(w.one::<i64>("SELECT count(*) FROM txn", &[]), 0);
}

#[test]
fn the_full_transfer_and_interest_change_only_the_principal_and_replay_or_undo_together() {
    let w = World::new("loan-post");
    let (id, payer) = accounts(&w);
    let rev = setup(&w, &id, &payer);
    let input = pay(&id, rev);
    w.refused("transaction.pay_loan", pay(&id, rev - 1));
    let mut stale = input.clone();
    stale["expected_owed"] = json!("0.99");
    w.refused("transaction.pay_loan", stale);
    assert_eq!(w.one::<i64>("SELECT count(*) FROM txn", &[]), 0);
    let command = Command::new("transaction.pay_loan", input.clone());
    let run = || {
        w.vault()
            .execute_keyed(
                &w.registry,
                &Principal::owner("phone"),
                &command,
                Some(&KeyMark {
                    key: "loan-payment",
                    asked: "car-loan-january",
                }),
            )
            .unwrap()
    };
    let saved = run();
    assert_eq!(saved.status, CommandStatus::Executed, "{:?}", saved.detail);
    assert!(run().replayed);
    let mut duplicate = input;
    duplicate["posted_on"] = json!("2026-01-16");
    duplicate["expected_owed"] = json!("828750.00");
    assert!(
        w.refused("transaction.pay_loan", duplicate)
            .contains("already")
    );
    assert_eq!(
        saved.output["payment"],
        json!({"amount":"17200.00","interest":"5950.00","principal":"11250.00"})
    );
    assert_eq!(w.one::<i64>("SELECT count(*) FROM loan_payment", &[]), 1);
    assert_eq!(
        w.one::<i64>("SELECT count(*) FROM transfer WHERE made_together=1", &[]),
        1
    );
    assert_eq!(
        w.one::<i64>("SELECT count(*) FROM txn WHERE entered='hand'", &[]),
        3
    );
    assert_eq!(
        w.one::<i64>(
            "SELECT amount_minor FROM txn_split WHERE category_id=?1",
            &[INTEREST]
        ),
        -595_000
    );
    assert_eq!(amount(&w, &payer), -1_720_000);
    assert_eq!(amount(&w, &id), -82_875_000);
    let undo = saved.output["undo"].clone();
    let undone = w.ok("transaction.undo_loan_payment", undo.clone());
    assert_eq!(undone["trashed"].as_array().unwrap().len(), 3);
    w.refused("transaction.undo_loan_payment", undo);
    assert_eq!(amount(&w, &id), -84_000_000);
    assert_eq!(amount(&w, &payer), 0);
    assert_eq!(w.one::<i64>("SELECT count(*) FROM loan_payment", &[]), 0);
    let again = w.ok("transaction.pay_loan", pay(&id, rev));
    w.ok(
        "transaction.edit",
        json!({"id":again["interest_id"],"memo":"Checked"}),
    );
    w.refused("transaction.undo_loan_payment", again["undo"].clone());
    assert_eq!(amount(&w, &id), -82_875_000);
}

#[test]
fn an_interruption_after_all_three_lines_leaves_no_payment_or_replay_marker() {
    let w = World::new("loan-interrupted");
    let (id, payer) = accounts(&w);
    let rev = setup(&w, &id, &payer);
    let command = Command::new("transaction.pay_loan", pay(&id, rev));
    let run = || {
        w.vault().execute_keyed(
            &w.registry,
            &Principal::owner("phone"),
            &command,
            Some(&KeyMark {
                key: "interrupted",
                asked: "january",
            }),
        )
    };
    w.commit(|tx| {
        tx.connection().execute_batch(
            "CREATE TEMP TRIGGER stop_loan BEFORE INSERT ON main.loan_payment
                WHEN (SELECT count(*) FROM txn)=3 AND (SELECT count(*) FROM transfer)=1
              BEGIN SELECT raise(ABORT, 'loan interruption'); END;",
        )?;
        Ok(())
    });
    let error = run().expect_err("the final write was interrupted");
    assert!(error.to_string().contains("loan interruption"), "{error}");
    for table in ["txn", "txn_split", "transfer", "loan_payment"] {
        assert_eq!(
            w.one::<i64>(&format!("SELECT count(*) FROM {table}"), &[]),
            0
        );
    }
    assert!(w.vault().recall_key("interrupted").unwrap().is_none());
    w.commit(|tx| {
        tx.connection()
            .execute_batch("DROP TRIGGER temp.stop_loan")?;
        Ok(())
    });
    assert_eq!(run().unwrap().status, CommandStatus::Executed);
    assert!(run().unwrap().replayed);
    assert_eq!(amount(&w, &id), -82_875_000);
}

#[test]
fn an_unavailable_payer_or_category_refuses_before_writing_and_a_final_extra_payment_is_capped() {
    let w = World::new("loan-preflight");
    let (id, payer) = accounts(&w);
    let rev = setup(&w, &id, &payer);
    w.ok("entity.trash", json!({"id":payer}));
    w.refused("transaction.pay_loan", pay(&id, rev));
    w.ok("entity.restore", json!({"id":payer}));
    w.ok("flag.set", json!({"id":INTEREST,"flag":"archived"}));
    w.refused("transaction.pay_loan", pay(&id, rev));
    assert_eq!(w.one::<i64>("SELECT count(*) FROM txn", &[]), 0);
    assert_eq!(w.one::<i64>("SELECT count(*) FROM transfer", &[]), 0);
    assert_eq!(w.one::<i64>("SELECT count(*) FROM loan_payment", &[]), 0);
    w.ok("flag.clear", json!({"id":INTEREST,"flag":"archived"}));
    let mut input = pay(&id, rev);
    input["extra"] = json!("1200000.00");
    let posted = w.ok("transaction.pay_loan", input);
    assert_eq!(posted["payment"]["amount"], "845950.00");
    assert_eq!(amount(&w, &id), 0);
    assert_eq!(amount(&w, &payer), -84_595_000);
    w.refused(
        "transaction.pay_loan",
        json!({"id":id,"expected_rev":rev,"posted_on":"2026-02-05","expected_owed": "0.00"}),
    );
    assert_eq!(w.one::<i64>("SELECT count(*) FROM loan_payment", &[]), 1);
}

#[test]
fn the_member_can_change_interest_and_a_replacement_must_be_unambiguous() {
    let w = World::new("loan-category");
    let (id, payer) = accounts(&w);
    let rev = setup(&w, &id, &payer);
    w.ok(
        "entity.retitle",
        json!({"id":INTEREST,"title":"Bank charges"}),
    );
    let missing = w.refused("transaction.pay_loan", pay(&id, rev));
    assert!(missing.contains("Interest"), "{missing}");
    w.ok("category.delete", json!({"id":INTEREST}));
    w.refused("transaction.pay_loan", pay(&id, rev));
    let chosen = w.ok(
        "category.add",
        json!({"title":"Interest","parent_id":"category:fees"}),
    );
    let second = w.ok(
        "category.add",
        json!({"title":"Interest","parent_id":"category:housing"}),
    );
    let ambiguous = w.refused("transaction.pay_loan", pay(&id, rev));
    assert!(ambiguous.contains("Interest"), "{ambiguous}");
    assert_eq!(w.one::<i64>("SELECT count(*) FROM txn", &[]), 0);
    w.ok("flag.set", json!({"id":second["id"],"flag":"archived"}));
    let result = w.ok("transaction.pay_loan", pay(&id, rev));
    assert_eq!(
        w.one::<String>(
            "SELECT category_id FROM txn_split WHERE txn_id=?1",
            &[result["interest_id"].as_str().unwrap()]
        ),
        chosen["id"].as_str().unwrap()
    );
}

#[test]
fn a_zero_rate_payment_keeps_its_interest_line_and_undo_clears_both_parts() {
    let w = World::new("loan-zero-rate");
    let (id, payer) = accounts(&w);
    let mut plan = terms(&payer);
    plan["annual_rate_bps"] = json!(0);
    let saved = w.ok(
        "account.set_loan",
        json!({"id":id,"expected_rev":revision(&w,&id),"terms":plan}),
    );
    let result = w.ok(
        "transaction.pay_loan",
        pay(&id, saved["rev"].as_i64().unwrap()),
    );
    assert_eq!(amount(&w, &id), -82_280_000);
    assert_eq!(
        w.one::<i64>(
            "SELECT amount_minor FROM txn_split WHERE category_id=?1",
            &[INTEREST]
        ),
        0
    );
    w.ok("transaction.undo_loan_payment", result["undo"].clone());
    assert_eq!(amount(&w, &id), -84_000_000);
}

#[test]
fn interest_is_searchable_and_restored_records_still_prevent_a_second_payment() {
    use centraid_media::sealed::BackupKeys;
    use centraid_vault::backup::restore::Restore;
    use centraid_vault::backup::snapshot::{self, Options};
    use centraid_vault::backup::state::DeviceState;
    use centraid_vault::backup::store::MemoryStore;

    let _pool = crate::common::backup_memory_shared();
    let w = World::new("loan-snapshot");
    let (id, payer) = accounts(&w);
    let rev = setup(&w, &id, &payer);
    let payment = w.ok("transaction.pay_loan", pay(&id, rev));
    assert_eq!(
        w.one::<i64>(
            "SELECT count(*) FROM search s JOIN entity e ON e.n=s.rowid
              WHERE search MATCH 'Interest' AND e.id=?1",
            &[payment["interest_id"].as_str().unwrap()],
        ),
        1,
    );
    let state = DeviceState::open_beside(w.vault().path()).unwrap();
    let keys = BackupKeys::from_root(&[1; 32], &[2; 32]);
    let store = MemoryStore::new("desk");
    let taken = snapshot::take_streaming(
        w.vault(),
        &keys,
        &state,
        &store,
        Options::at(crate::backup_support::T0),
    )
    .unwrap();
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("loan.db");
    Restore::open(&keys, &[&store], &taken.root.name)
        .unwrap()
        .records(&path)
        .unwrap();
    let copy = centraid_vault::Vault::open(&path).unwrap();
    let run = |name: &str, input| {
        copy.execute(
            &w.registry,
            &Principal::owner("phone"),
            &Command::new(name, input),
        )
        .unwrap()
    };
    let mut duplicate = pay(&id, rev);
    duplicate["expected_owed"] = json!("828750.00");
    assert_eq!(
        run("transaction.pay_loan", duplicate).status,
        CommandStatus::Failed
    );
    assert_eq!(
        run("transaction.undo_loan_payment", payment["undo"].clone()).status,
        CommandStatus::Executed
    );
    assert_eq!(
        run("transaction.pay_loan", pay(&id, rev)).status,
        CommandStatus::Executed
    );
}

#[test]
fn the_portable_loan_links_existing_lines_and_never_recreates_them_when_imported() {
    let w = World::new("loan-portable");
    let (id, payer) = accounts(&w);
    let rev = setup(&w, &id, &payer);
    w.ok("transaction.pay_loan", pay(&id, rev));
    let exported = ledger(&w);
    let plan = exported["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == id)
        .unwrap()["loan"]
        .clone();
    assert_eq!(plan, terms(&payer));
    let mut marker = exported["loan_payments"][0].clone();
    assert_eq!(marker["month"], "2026-01");
    assert_eq!(marker["id"], id);
    w.ok("entity.trash", json!({"id":id}));
    assert_eq!(ledger(&w)["loan_payments"], json!([]));
    w.ok("entity.restore", json!({"id":id}));
    assert_eq!(ledger(&w)["loan_payments"], exported["loan_payments"]);
    let other = World::new("loan-import");
    other.ok(
        "account.add",
        json!({"id":payer,"title":"Savings","type":"savings","currency":"INR"}),
    );
    other.ok(
        "account.add",
        json!({"id":id,"title":"Car loan","type":"loan","currency":"INR",
        "opening_owed":true,"opening": "840000.00","opening_on":"2025-12-24"}),
    );
    let restored = other.ok(
        "account.set_loan",
        json!({"id":id,"expected_rev":revision(&other,&id),"terms":plan}),
    );
    marker["expected_rev"] = restored["rev"].clone();
    other.refused("transaction.import_loan_payment", marker.clone());
    other.ok(
        "transaction.transfer",
        json!({"id":marker["outflow_id"],"other_id":marker["inflow_id"],
        "account_id":payer,"to_account_id":id,"amount": "17200.00","posted_on":"2026-01-05"}),
    );
    other.ok(
        "transaction.add",
        json!({"id":marker["interest_id"],"account_id":id,"title":"Interest",
        "category_id":INTEREST,"amount": "5950.00", "flow": "out","posted_on":"2026-01-05"}),
    );
    let linked = other.ok("transaction.import_loan_payment", marker.clone());
    other.refused("transaction.import_loan_payment", marker);
    assert_eq!(ledger(&other)["loan_payments"], exported["loan_payments"]);
    other.ok("transaction.undo_loan_payment", linked["undo"].clone());
    assert_eq!(amount(&other, &id), -82_875_000);
    assert_eq!(
        other.one::<i64>(
            "SELECT count(*) FROM entity WHERE kind='transaction' AND deleted_at IS NULL",
            &[]
        ),
        3
    );
    w.ok("entity.trash", json!({"id":id}));
    w.ok("entity.purge", json!({"id":id}));
    assert_eq!(w.one::<i64>("SELECT count(*) FROM loan_payment", &[]), 0);
}

#[test]
fn a_repeat_into_a_loan_splits_out_the_interest_once_a_month_and_undoes_it_together() {
    let w = World::new("loan-repeat");
    let (id, payer) = accounts(&w);
    let rev = setup(&w, &id, &payer);
    w.scratch.clock.advance_days(60);
    w.ok("transaction.pay_loan", pay(&id, rev));
    let owed_after_one = 82_875_000;
    let repeat = |mode: &str, day: &str| {
        json!({"id":w.mint(),"account_id":payer,"to_account_id":id,"term":{
            "starts_on":day,"rrule":"FREQ=MONTHLY","mode":mode,
            "payment":{"title":"Car loan","amount": "17200.00", "flow": "out"}}})
    };
    let added = w.ok("transaction.add_repeat", repeat("auto", "2026-01-05"));
    let days = added["added"].as_array().unwrap();
    assert_eq!(days.len(), 2);
    assert_eq!(days[0]["decision"], "skip", "January is already paid");
    assert_eq!(days[1]["decision"], "auto");
    let interest = (owed_after_one * 850 + 60_000) / 120_000;
    let owed = |day: &str| -> i64 {
        -w.vault()
            .read(|db| balance_on(db, &id, day))
            .unwrap()
            .unwrap()
    };
    assert_eq!(owed("2026-02-28"), owed_after_one - (1_720_000 - interest));
    assert_eq!(
        w.one::<i64>("SELECT count(*) FROM loan_payment", &[]),
        2,
        "each month is linked once"
    );
    let undone = w.ok("transaction.restore_repeat", added["undo"].clone());
    assert_eq!(undone["trashed"].as_array().unwrap().len(), 3);
    assert_eq!(owed("2026-02-28"), owed_after_one);

    let asked = w.ok("transaction.add_repeat", repeat("ask", "2026-01-05"));
    let answer = |rev: &Value, day: &str| json!({"id":asked["id"],"expected_rev":rev,"day":day,"decision":"add"});
    let reason = w.refused(
        "transaction.respond_repeat",
        answer(&json!(1), "2026-01-05"),
    );
    assert!(reason.contains("already recorded"), "{reason}");
    let paid = w.ok(
        "transaction.respond_repeat",
        answer(&json!(1), "2026-02-05"),
    );
    assert_eq!(owed("2026-02-28"), owed_after_one - (1_720_000 - interest));
    w.ok("transaction.restore_repeat", paid["undo"].clone());
    assert_eq!(owed("2026-02-28"), owed_after_one);
}

#[test]
fn a_month_is_free_again_once_its_recorded_lines_are_in_the_trash() {
    let w = World::new("loan-retry");
    let (id, payer) = accounts(&w);
    let rev = setup(&w, &id, &payer);
    let first = w.ok("transaction.pay_loan", pay(&id, rev));
    w.ok(
        "entity.trash",
        json!({"ids":[first["outflow_id"], first["inflow_id"]]}),
    );
    let mut again = pay(&id, rev);
    again["expected_owed"] = json!("845950.00");
    w.refused("transaction.pay_loan", again);
    w.ok("entity.trash", json!({"id":first["interest_id"]}));
    let second = w.ok("transaction.pay_loan", pay(&id, rev));
    assert_ne!(first["outflow_id"], second["outflow_id"]);
    assert_eq!(w.one::<i64>("SELECT count(*) FROM loan_payment", &[]), 1);
}
