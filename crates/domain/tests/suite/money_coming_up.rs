use crate::common::{World, Year3Shape};
use centraid_domain::apps::money::{
    self, coming_up,
    coming_up::{Flow, Source},
};
use centraid_domain::read::{Args, DEFAULT_PAGE};
use serde_json::{Value, json};

fn account(world: &World, title: &str, currency: &str) -> String {
    world.made(
        "account.add",
        json!({"title":title,"type":"checking","currency":currency}),
    )
}

fn history(world: &World, account: &str, title: &str, amount: i64, currency: &str, dates: &[&str]) {
    let records: Vec<_> = dates
        .iter()
        .map(|day| {
            json!({
                "external_id":format!("{account}/{title}/{day}"),
                "fields":{"title":title,"posted_on":day,"amount": centraid_vault::commands::money::magnitude(amount, currency), "flow": centraid_vault::commands::money::flow(amount)}
            })
        })
        .collect();
    world.ok(
        "follow.statement",
        json!({
            "origin":{"ref":account,"fills":account,"label":"Bank"},"records":records
        }),
    );
}

fn monthly(world: &World, account: &str, title: &str, amount: i64, day: &str) -> Value {
    json!({"id":world.vault.ids().next(),"account_id":account,
        "term":{"starts_on":day,"rrule":"FREQ=MONTHLY","mode":"ask",
         "payment":{"title":title,"amount": centraid_vault::commands::money::magnitude(amount, "USD"), "flow": centraid_vault::commands::money::flow(amount)}}})
}

#[test]
fn one_read_across_accounts_and_pages_projects_through_the_last_day_in_each_currency() {
    let world = World::new("coming-up-year-three");
    world.seed_year3();
    let usd = account(&world, "Checking", "USD");
    let inr = account(&world, "Current", "INR");
    let dates = ["2025-12-31", "2026-01-31", "2026-02-28"];
    history(&world, &usd, "Cloud", -299, "USD", &dates);
    history(&world, &inr, "Cloud", -299, "INR", &dates);
    history(
        &world,
        &usd,
        "Transit",
        -125,
        "USD",
        &["2026-02-11", "2026-02-18", "2026-02-25"],
    );
    history(
        &world,
        &usd,
        "Insufficient",
        -100,
        "USD",
        &["2026-01-04", "2026-02-04"],
    );
    world.ok(
        "transaction.add_repeat",
        monthly(&world, &usd, "  CLOUD  ", -299, "2026-03-28"),
    );
    world.ok(
        "transaction.add_repeat",
        monthly(&world, &usd, "Pay", 83000, "2026-03-31"),
    );
    let mut transfer = monthly(&world, &usd, "Move", -30000, "2026-03-01");
    transfer["to_account_id"] = json!(inr);
    transfer["term"]["payment"]["to_amount"] = json!("24500.00");
    world.ok("transaction.add_repeat", transfer);
    world.ok(
        "transaction.add_repeat",
        monthly(&world, &usd, "Later", -1000, "2026-04-01"),
    );
    let reader = world.reader();
    let read = money::READS
        .iter()
        .find(|d| d.name == "money.coming_up")
        .unwrap();
    let plan = reader.inspect(read).unwrap();
    assert!(
        plan.findings.is_empty(),
        "{:?} {:?}",
        plan.findings,
        plan.plan
    );
    for index in ["txn_by_day", "money_repeat_terms_by_window"] {
        assert!(
            plan.plan.iter().any(|line| line.detail.contains(index)),
            "{:?}",
            plan.plan
        );
    }
    let before = reader.answered();
    let data = coming_up(&reader, "2026-03-01").unwrap();
    let expected_pages = (Year3Shape::YEAR_3.transactions + 11 + 3).div_ceil(DEFAULT_PAGE);
    assert_eq!(reader.answered() - before, expected_pages as u64);
    assert_eq!(data.through, "2026-03-31");
    assert_eq!(
        data.payments
            .iter()
            .map(|row| (row.day.as_str(), row.title.as_str()))
            .collect::<Vec<_>>(),
        [
            ("2026-03-01", "Move"),
            ("2026-03-04", "Transit"),
            ("2026-03-11", "Transit"),
            ("2026-03-18", "Transit"),
            ("2026-03-25", "Transit"),
            ("2026-03-28", "CLOUD"),
            ("2026-03-31", "Cloud"),
            ("2026-03-31", "Pay")
        ]
    );
    assert_eq!(data.payments[0].to_amount_minor, Some(2450000));
    assert_eq!(data.payments[0].to_currency.as_deref(), Some("INR"));
    assert!(matches!(data.payments[5].source, Source::Repeat { .. }));
    assert!(matches!(
        data.payments[6].source,
        Source::Estimate { occurrences: 3, .. }
    ));
    assert_eq!(
        data.totals["USD"],
        Flow {
            incoming_minor: Some(83000),
            outgoing_minor: Some(799)
        }
    );
    assert_eq!(
        data.totals["INR"],
        Flow {
            incoming_minor: None,
            outgoing_minor: Some(299)
        }
    );
    let latest = coming_up(&reader, "2026-03-31").unwrap();
    assert!(latest.payments.iter().all(|item| item.day == "2026-03-31"));
}

#[test]
fn a_known_source_remains_one_payment_when_the_member_changes_the_payee_amount_or_day() {
    let world = World::new("coming-up-authority");
    let usd = account(&world, "Checking", "USD");
    history(
        &world,
        &usd,
        "MUSIC SERVICE",
        -799,
        "USD",
        &["2025-10-14", "2025-11-14", "2025-12-14"],
    );
    let reader = world.reader();
    let source = reader
        .run(&money::TXN_ACTIVITY, &Args::new())
        .unwrap()
        .rows
        .remove(0)
        .id;
    world.ok(
        "task.add",
        json!({"title":"Music","due":"2026-01-16","reminders":[1440],
        "capture":{"tags":["bill"],"links":[source]}}),
    );
    world.ok(
        "task.add",
        json!({"title":"Unrelated","due":"2026-01-16","reminders":[1440],
        "capture":{"tags":["bill"]}}),
    );
    let prior = coming_up(&reader, "2026-01-01").unwrap();
    assert_eq!(prior.payments.len(), 1);
    assert_eq!(prior.payments[0].day, "2026-01-14");
    let mut input = monthly(&world, &usd, "Music", -899, "2026-01-16");
    input["source_id"] = json!(source);
    let id = world.made("transaction.add_repeat", input);
    let now = coming_up(&reader, "2026-01-01").unwrap();
    assert_eq!(now.payments.len(), 1);
    assert_eq!(now.payments[0].day, "2026-01-16");
    assert!(now.payments[0].linked_bill);
    assert_eq!(now.totals["USD"].outgoing_minor, Some(899));
    let skipped = world.ok(
        "transaction.respond_repeat",
        json!({"id":id,"expected_rev":1,"day":"2026-01-16","decision":"skip"}),
    );
    let after = coming_up(&reader, "2026-01-01").unwrap();
    assert!(after.payments.is_empty());
    assert!(after.totals.is_empty());
    world.ok("transaction.restore_repeat", skipped["undo"].clone());
    let restored = coming_up(&reader, "2026-01-01").unwrap();
    assert_eq!(restored.payments.len(), 1);
    assert!(matches!(
        restored.payments[0].source,
        Source::Repeat { revision: 3, .. }
    ));
    assert_eq!(restored.totals, now.totals);
    assert_eq!(
        reader
            .all(&centraid_domain::apps::reminders::OPEN_BILLS, &Args::new())
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn no_payment_is_guessed_from_a_task_a_transfer_trash_or_too_few_statement_days() {
    let world = World::new("coming-up-exclusions");
    let from = account(&world, "Checking", "USD");
    let to = account(&world, "Savings", "USD");
    let dates = ["2026-01-07", "2026-01-14", "2026-01-21"];
    history(&world, &from, "Move", -900, "USD", &dates);
    history(&world, &from, "Cancelled", -400, "USD", &dates);
    history(
        &world,
        &from,
        "Outside",
        -300,
        "USD",
        &["2025-10-07", "2025-11-07", "2025-12-07"],
    );
    history(
        &world,
        &from,
        "Future",
        -100,
        "USD",
        &["2026-01-14", "2026-01-21", "2026-01-28"],
    );
    let reader = world.reader();
    let payments = reader.run(&money::TXN_ACTIVITY, &Args::new()).unwrap().rows;
    let txn = |title: &str| &payments.iter().find(|row| row.title == title).unwrap().id;
    let inflow = world.made(
        "transaction.add",
        json!({"title":"Move","account_id":to,"amount": "9.00", "flow": "in","posted_on":"2026-01-21"}),
    );
    world.ok(
        "transaction.link_transfer",
        json!({"id":txn("Move"),"other_id":inflow}),
    );
    world.ok("entity.trash", json!({"id":txn("Cancelled")}));
    world.ok(
        "task.add",
        json!({"title":"Electricity","due":"2026-01-26","capture":{"tags":["bill"]}}),
    );
    let data = coming_up(&reader, "2026-01-22").unwrap();
    assert!(data.payments.is_empty(), "{:?}", data.payments);
    assert!(data.totals.is_empty());
    assert!(coming_up(&reader, "2026-02-29").is_err());
    assert_eq!(
        coming_up(&reader, "2028-02-29").unwrap().through,
        "2028-02-29"
    );
}
