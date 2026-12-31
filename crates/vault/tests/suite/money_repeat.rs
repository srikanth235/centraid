use crate::common::world::World;
use base64::Engine;
use centraid_vault::commands::money_repeat::{catch_up_batch, payment_days};
use centraid_vault::{Command, Principal, SeededIds, Vault};
use serde_json::{Value, json};

fn account(w: &World, name: &str, currency: &str) -> String {
    w.ok(
        "account.add",
        json!({"title":name,"type":"checking","currency":currency}),
    )["id"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn repeat(w: &World, account: &str, start: &str, mode: &str) -> Value {
    json!({"id":w.mint(),"account_id":account, "term":{
        "starts_on":start,"rrule":"FREQ=MONTHLY","mode":mode,
        "payment":{"title":"Apartment rent","memo":"Lease","amount": "123.00", "flow": "out"}
    }})
}

fn catch_up(vault: &Vault, registry: &centraid_vault::Registry) -> usize {
    let mut cursor = String::new();
    let mut total = 0;
    loop {
        let batch = catch_up_batch(vault, registry, &Principal::owner("phone"), &cursor).unwrap();
        assert!(batch.added <= 100);
        total += batch.added;
        let Some(next) = batch.next else {
            break;
        };
        assert!(next != cursor || batch.added > 0);
        cursor = next;
    }
    total
}

#[test]
fn the_original_day_recovers_after_short_months_and_the_end_is_inclusive() {
    for (rule, start, expected) in [
        (
            "FREQ=MONTHLY;COUNT=4",
            "2028-01-31",
            vec!["2028-01-31", "2028-02-29", "2028-03-31", "2028-04-30"],
        ),
        (
            "FREQ=MONTHLY;BYMONTHDAY=31;UNTIL=20280229",
            "2028-01-01",
            vec!["2028-01-31", "2028-02-29"],
        ),
        (
            "FREQ=MONTHLY;COUNT=3",
            "2027-01-30",
            vec!["2027-01-30", "2027-02-28", "2027-03-30"],
        ),
        (
            "FREQ=YEARLY;COUNT=2",
            "2028-02-29",
            vec!["2028-02-29", "2029-02-28"],
        ),
        (
            "FREQ=WEEKLY;INTERVAL=2;COUNT=3",
            "2027-01-02",
            vec!["2027-01-02", "2027-01-16", "2027-01-30"],
        ),
    ] {
        assert_eq!(payment_days(rule, start, start, "2031-01-01", 10), expected);
    }
}

#[test]
fn missed_automatic_days_are_caught_up_across_reopens_and_a_purged_line_stays_gone() {
    let w = World::new("repeat-missed");
    let id = account(&w, "Everyday", "USD");
    let mut input = repeat(&w, &id, "2026-01-02", "auto");
    input["term"]["rrule"] = json!("FREQ=DAILY;COUNT=214");
    let added = w.ok("transaction.add_repeat", input.clone());
    assert_eq!(added["added"], json!([]));
    w.refused("transaction.add_repeat", input.clone());
    w.ok(
        "transaction.respond_repeat",
        json!({"id":input["id"], "expected_rev":1, "day":"2026-01-04","decision":"skip"}),
    );
    w.scratch.clock.advance_days(230);
    let first = catch_up_batch(w.vault(), &w.registry, &Principal::owner("phone"), "").unwrap();
    assert_eq!(first.added, 100);
    let reopened = Vault::open_with(
        w.vault().path(),
        Box::new(w.scratch.clock.clone()),
        Box::new(SeededIds::new("repeat-reopened")),
    )
    .unwrap();
    assert_eq!(catch_up(&reopened, &w.registry), 113);
    assert_eq!(catch_up(&reopened, &w.registry), 0);
    assert_eq!(
        w.one::<i64>("SELECT count(*) FROM txn WHERE entered='hand'", &[]),
        213
    );
    assert_eq!(
        w.one::<i64>("SELECT count(DISTINCT posted_on) FROM txn", &[]),
        213
    );
    assert_eq!(
        w.one::<i64>("SELECT count(*) FROM txn WHERE posted_on='2026-01-04'", &[]),
        0
    );
    let line = w.one::<String>("SELECT id FROM txn ORDER BY posted_on DESC LIMIT 1", &[]);
    w.ok("entity.trash", json!({"id":line}));
    w.ok("entity.purge", json!({"id":line}));
    assert_eq!(catch_up(w.vault(), &w.registry), 0);
    assert_eq!(w.one::<i64>("SELECT count(*) FROM txn", &[]), 212);
}

#[test]
fn keyed_retry_does_not_post_twice_and_undo_is_one_guarded_inverse() {
    let w = World::new("repeat-keyed");
    let id = account(&w, "Everyday", "USD");
    let input = repeat(&w, &id, "2025-10-31", "auto");
    let command = Command::new("transaction.add_repeat", input.clone());
    let principal = Principal::owner("phone");
    let key = w.mint();
    let run = || {
        w.vault()
            .execute_keyed(
                &w.registry,
                &principal,
                &command,
                Some(&centraid_vault::action_key::KeyMark {
                    key: &key,
                    asked: "transaction.add_repeat",
                }),
            )
            .unwrap()
    };
    let added = run();
    assert_eq!(added.output["added"].as_array().unwrap().len(), 3);
    assert!(run().replayed);
    assert_eq!(w.one::<i64>("SELECT count(*) FROM txn", &[]), 3);
    let undone = w.ok("transaction.restore_repeat", added.output["undo"].clone());
    assert_eq!(undone["trashed"].as_array().unwrap().len(), 3);
    assert_eq!(w.one::<i64>("SELECT count(*) FROM money_repeat", &[]), 0);
    assert_eq!(
        w.one::<i64>(
            "SELECT count(*) FROM entity WHERE kind='transaction' AND deleted_at IS NULL",
            &[]
        ),
        0
    );
    w.refused("transaction.restore_repeat", added.output["undo"].clone());
}

#[test]
fn a_changed_repeat_keeps_earlier_unanswered_days_and_undo_reopens_a_day() {
    let w = World::new("repeat-ask");
    let account = account(&w, "Checking", "USD");
    let input = repeat(&w, &account, "2025-11-30", "ask");
    let id = &input["id"];
    w.ok("transaction.add_repeat", input.clone());
    let mut term = input["term"].clone();
    term["payment"]["amount"] = json!("99.00");
    term["payment"]["flow"] = json!("in");
    let saved = w.ok(
        "transaction.edit_repeat",
        json!({"id":id,"expected_rev":1,"term":term}),
    );
    assert_eq!(saved["revision"], 2);
    let resolve = |day: &str, decision: &str, rev: i64| json!({"id":id,"expected_rev":rev,"day":day,"decision":decision});
    w.refused(
        "transaction.respond_repeat",
        resolve("2025-11-30", "add", 1),
    );
    w.refused(
        "transaction.respond_repeat",
        resolve("2025-12-21", "add", 2),
    );
    w.refused(
        "transaction.respond_repeat",
        resolve("2026-01-30", "add", 2),
    );
    let old = w.ok(
        "transaction.respond_repeat",
        resolve("2025-11-30", "add", 2),
    );
    w.refused(
        "transaction.respond_repeat",
        resolve("2025-11-30", "add", 3),
    );
    assert_eq!(w.one::<i64>("SELECT amount_minor FROM txn", &[]), -12300);
    let change = resolve("2025-12-30", "change", 3);
    w.refused("transaction.respond_repeat", change.clone());
    let mut changed = change;
    changed["payment"] = json!({"title":"One exception","amount": "7.99", "flow": "out","category_id":"category:fees"});
    let answer = w.ok("transaction.respond_repeat", changed);
    assert_eq!(
        w.one::<i64>("SELECT amount_minor FROM txn_split", &[]),
        -799
    );
    w.refused("transaction.restore_repeat", old["undo"].clone());
    w.ok("transaction.restore_repeat", answer["undo"].clone());
    let skipped = w.ok(
        "transaction.respond_repeat",
        resolve("2025-12-30", "skip", 5),
    );
    w.ok("transaction.restore_repeat", skipped["undo"].clone());
    w.ok(
        "transaction.respond_repeat",
        resolve("2025-12-30", "skip", 7),
    );
    w.scratch.clock.advance_days(30);
    w.ok(
        "transaction.respond_repeat",
        resolve("2026-01-30", "add", 8),
    );
    assert_eq!(
        w.one::<i64>(
            "SELECT amount_minor FROM txn WHERE posted_on='2026-01-30'",
            &[]
        ),
        9900
    );
    let stopped = w.ok("transaction.stop_repeat", json!({"id":id,"expected_rev":9}));
    w.refused(
        "transaction.respond_repeat",
        resolve("2026-02-28", "skip", 10),
    );
    w.ok("transaction.restore_repeat", stopped["undo"].clone());
    w.ok(
        "transaction.respond_repeat",
        resolve("2026-02-28", "skip", 11),
    );
}

#[test]
fn transfer_legs_post_together_and_undo_refuses_a_changed_payment() {
    let w = World::new("repeat-transfer");
    let from = account(&w, "Checking", "USD");
    let to = account(&w, "Card", "EUR");
    let mut plan = repeat(&w, &from, "2026-01-01", "auto");
    plan["to_account_id"] = json!(from);
    w.refused("transaction.add_repeat", plan.clone());
    plan["to_account_id"] = json!(to);
    w.refused("transaction.add_repeat", plan.clone());
    plan["term"]["payment"]["to_amount"] = json!("115.00");
    let saved = w.ok("transaction.add_repeat", plan);
    assert_eq!(
        w.strings("SELECT amount_minor FROM txn ORDER BY amount_minor", &[]),
        ["-12300", "11500"]
    );
    assert_eq!(w.one::<i64>("SELECT count(*) FROM transfer", &[]), 1);
    w.ok(
        "transaction.edit",
        json!({"id":saved["added"][0]["txn_id"],"memo":"Reviewed"}),
    );
    w.refused("transaction.restore_repeat", saved["undo"].clone());
    assert_eq!(
        w.one::<i64>(
            "SELECT count(*) FROM entity WHERE kind='transaction' AND deleted_at IS NULL",
            &[]
        ),
        2
    );
}

#[test]
fn portable_schedule_roundtrips_and_follows_its_account() {
    let w = World::new("repeat-portable");
    let account = account(&w, "Savings", "USD");
    let input = repeat(&w, &account, "2026-01-31", "ask");
    let added = w.ok("transaction.add_repeat", input.clone());
    w.ok(
        "transaction.respond_repeat",
        json!({"id":input["id"],"expected_rev":1,"day":"2026-01-31","decision":"skip"}),
    );
    let export = || {
        let data = w.ok("transaction.export_json", json!({}));
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(data["content"].as_str().unwrap())
            .unwrap();
        serde_json::from_slice::<Value>(&bytes).unwrap()["repeats"].clone()
    };
    let items = export();
    assert_eq!(items[0]["days"][0]["decision"], "skip");
    assert_eq!(items[0]["schedule"]["id"], added["id"]);
    w.ok("entity.trash", json!({"id":account}));
    assert_eq!(export(), json!([]));
    assert_eq!(catch_up(w.vault(), &w.registry), 0);
    w.ok("entity.restore", json!({"id":account}));
    assert_eq!(export(), items);
    let mut item = items[0].clone();
    item["schedule"]["id"] = json!(w.mint());
    let imported = w.ok("transaction.import_repeat", json!({"item":item}));
    assert_eq!(export().as_array().unwrap().len(), 2);
    w.refused("transaction.import_repeat", json!({"item":item}));
    w.ok("transaction.restore_repeat", imported["undo"].clone());
    assert_eq!(export(), items);
    w.ok("entity.trash", json!({"id":account}));
    w.ok("entity.purge", json!({"id":account}));
    assert_eq!(
        w.one::<i64>("SELECT count(*) FROM money_repeat_day", &[]),
        0
    );
    assert_eq!(
        w.one::<i64>("SELECT count(*) FROM money_repeat_term", &[]),
        0
    );
}

#[test]
fn invalid_schedules_and_duplicate_days_leave_no_partial_posting() {
    let w = World::new("repeat-invalid");
    let account = account(&w, "Savings", "USD");
    let input = repeat(&w, &account, "2026-01-01", "auto");
    for (field, value) in [
        ("rrule", json!("FREQ=HOURLY")),
        ("starts_on", json!("2026-02-29")),
        ("rrule", json!("FREQ=MONTHLY;UNTIL=20250101")),
        ("mode", json!("assume")),
    ] {
        let mut bad = input.clone();
        bad["term"][field] = value;
        w.refused("transaction.add_repeat", bad);
    }
    assert_eq!(w.one::<i64>("SELECT count(*) FROM money_repeat", &[]), 0);
    w.ok("transaction.add_repeat", input.clone());
    let duplicate=w.vault().commit(|tx| {
        tx.connection().execute("INSERT INTO money_repeat_day(repeat_id,day,revision,decision) SELECT id,'2026-01-01',2,NULL FROM money_repeat",[])?;
        Ok(())
    });
    assert!(duplicate.is_err());
    assert_eq!(
        w.one::<i64>("SELECT count(*) FROM money_repeat_day", &[]),
        1
    );
}

#[test]
fn a_repeat_is_found_under_its_account_and_undo_updates_the_words() {
    let w = World::new("repeat-search");
    let account = account(&w, "Savings", "USD");
    let input = repeat(&w, &account, "2026-01-31", "ask");
    let id = &input["id"];
    let found = |word: &str| {
        w.one::<i64>(
            "SELECT count(*) FROM search s JOIN entity e ON e.n=s.rowid
               WHERE search MATCH ?1 AND e.id=?2",
            &[&format!("\"{word}\""), &account],
        )
    };
    w.ok("transaction.add_repeat", input.clone());
    assert_eq!((found("apartment"), found("lease")), (1, 1));
    let mut term = input["term"].clone();
    term["payment"]["title"] = json!("Membership");
    let change = w.ok(
        "transaction.edit_repeat",
        json!({"id":id,"expected_rev":1,"term":term}),
    );
    assert_eq!((found("apartment"), found("membership")), (0, 1));
    w.ok("transaction.restore_repeat", change["undo"].clone());
    assert_eq!((found("apartment"), found("membership")), (1, 0));
    let stop = w.ok("transaction.stop_repeat", json!({"id":id,"expected_rev":3}));
    assert_eq!(found("apartment"), 0);
    w.ok("transaction.restore_repeat", stop["undo"].clone());
    assert_eq!(found("apartment"), 1);
}

#[test]
fn corrected_currencies_keep_each_written_side_and_refuse_lost_fractions() {
    let w = World::new("repeat-currency");
    let from = account(&w, "Salary", "USD");
    let to = account(&w, "Savings", "USD");
    let mut plan = repeat(&w, &from, "2026-02-01", "ask");
    plan["to_account_id"] = json!(to);
    w.ok("transaction.add_repeat", plan.clone());
    w.ok("account.edit", json!({"id":to,"currency":"JPY"}));
    assert_eq!(
        w.one::<i64>("SELECT to_amount_minor FROM money_repeat_term", &[]),
        123
    );
    assert_eq!(
        w.one::<i64>("SELECT amount_minor FROM money_repeat_term", &[]),
        -12300
    );
    w.refused(
        "transaction.stop_repeat",
        json!({"id":plan["id"],"expected_rev":1}),
    );
    w.ok("account.edit", json!({"id":to,"currency":"USD"}));
    assert_eq!(
        w.one::<i64>("SELECT to_amount_minor IS NULL FROM money_repeat_term", &[]),
        1
    );
    plan["term"]["payment"]["amount"] = json!("124.99");
    w.ok(
        "transaction.edit_repeat",
        json!({"id":plan["id"],"term":plan["term"],"expected_rev":3}),
    );
    w.refused("account.edit", json!({"id":to,"currency":"JPY"}));
    assert_eq!(
        w.one::<i64>(
            "SELECT count(*) FROM money_repeat_term WHERE to_amount_minor IS NOT NULL",
            &[]
        ),
        0
    );
}

#[test]
fn a_replayed_transfer_answer_has_two_legs_once_and_one_undo() {
    let w = World::new("repeat-transfer-replay");
    let from = account(&w, "Current", "USD");
    let to = account(&w, "Reserve", "USD");
    let mut plan = repeat(&w, &from, "2026-01-01", "ask");
    plan["to_account_id"] = json!(to);
    w.ok("transaction.add_repeat", plan.clone());
    let answer = json!({"id":plan["id"],"expected_rev":1,"day":"2026-01-01","decision":"add"});
    let command = Command::new("transaction.respond_repeat", answer.clone());
    let key = w.mint();
    let run = || {
        w.vault()
            .execute_keyed(
                &w.registry,
                &Principal::owner("phone"),
                &command,
                Some(&centraid_vault::action_key::KeyMark {
                    key: &key,
                    asked: "transaction.respond_repeat",
                }),
            )
            .unwrap()
    };
    let saved = run();
    assert!(run().replayed);
    w.refused("transaction.respond_repeat", answer);
    assert_eq!(w.one::<i64>("SELECT count(*) FROM txn", &[]), 2);
    assert_eq!(w.one::<i64>("SELECT count(*) FROM transfer", &[]), 1);
    assert_eq!(w.one::<i64>("SELECT sum(amount_minor) FROM txn", &[]), 0);
    w.ok("transaction.restore_repeat", saved.output["undo"].clone());
    assert_eq!(
        w.one::<i64>(
            "SELECT count(*) FROM entity WHERE kind='transaction' AND deleted_at IS NULL",
            &[]
        ),
        0
    );
    assert_eq!(
        w.one::<i64>("SELECT count(*) FROM money_repeat_day", &[]),
        0
    );
}
