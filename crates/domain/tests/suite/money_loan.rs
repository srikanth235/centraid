use crate::common::World;
use centraid_domain::apps::money::{LOAN, Loan};
use centraid_domain::read::{Args, Reader};
use centraid_vault::CommandStatus;
use serde_json::json;

fn loan_on(reader: &Reader, id: &str, day: &str) -> Option<Loan> {
    let rows = reader
        .run(&LOAN, &Args::new().text("id", id).day("day", day))
        .expect("loan snapshot")
        .rows;
    assert!(rows.len() <= 1);
    rows.into_iter().next()
}

fn setup(world: &World, id: &str, rev: i64) {
    let bank = world.made(
        "account.add",
        json!({"title":"HDFC Savings","type":"savings","currency":"INR"}),
    );
    world.ok(
        "account.set_loan",
        json!({"id":id,"expected_rev":rev,"terms":{
            "first": "1200000.00","annual_rate_bps":850,"payment": "17200.00",
            "payment_day":5,"paying_account_id":bank
        }}),
    );
}

#[test]
fn fees_and_interest_remain_separate_choices_in_a_new_vault() {
    let world = World::new("money-interest-choices");
    let categories = world
        .reader()
        .run(&centraid_domain::apps::money::CATEGORIES, &Args::new())
        .unwrap()
        .rows;
    for id in ["category:fees", centraid_vault::commands::loan::INTEREST] {
        assert!(categories.iter().any(|row| row.id == id));
        assert!(
            !categories
                .iter()
                .any(|row| row.parent_id.as_deref() == Some(id))
        );
    }
}

#[test]
fn one_indexed_read_supports_the_loan_and_extra_payment_preview_at_year_three() {
    let world = World::new("money-loan-forecast");
    world.seed_year3();
    let id = world.made(
        "account.add",
        json!({"title":"Car loan","type":"loan","currency":"INR",
              "opening_owed":true,"opening": "840000.00","opening_on":"2025-12-24"}),
    );
    let reader = world.reader();
    let inspection = reader.inspect(&LOAN.decl).expect("loan read plan");
    assert!(
        inspection.findings.is_empty(),
        "{:?} {:?}",
        inspection.findings,
        inspection.plan
    );
    assert!(
        inspection
            .plan
            .iter()
            .any(|line| line.detail.contains("txn_by_account_day"))
    );
    let initial = loan_on(&reader, &id, "2026-11-24").unwrap();
    assert!(initial.terms.is_none());
    setup(&world, &id, initial.revision);
    let before = reader.answered();
    let loan = loan_on(&reader, &id, "2026-11-24").unwrap();
    assert_eq!(loan.payer_title.as_deref(), Some("HDFC Savings"));
    let preview = loan.project(500_000).unwrap().unwrap();
    assert_eq!(preview.still_to_pay_minor, 84_000_000);
    assert_eq!(preview.paid_minor, 36_000_000);
    let scheduled = preview.scheduled.unwrap();
    assert_eq!(scheduled.next_on, "2026-12-05");
    assert_eq!(scheduled.next.interest_minor, 595_000);
    assert_eq!(scheduled.months, 61);
    assert_eq!(scheduled.last_on, "2031-12-05");
    assert_eq!(scheduled.interest_minor, 19_454_047);
    let faster = preview.with_extra.unwrap();
    assert_eq!(faster.months, 45);
    assert_eq!(faster.last_on, "2030-08-05");
    assert_eq!(preview.months_saved, Some(16));
    assert_eq!(preview.interest_saved_minor, Some(5_322_587));
    assert_eq!(reader.answered() - before, 1);

    world.ok(
        "transaction.pay_loan",
        json!({"id":id,"expected_rev":loan.revision,"posted_on":scheduled.next_on,
               "expected_owed": centraid_vault::commands::money::decimal(preview.still_to_pay_minor, &loan.currency)}),
    );
    for as_of in ["2026-11-24", "2026-12-04"] {
        let earlier = loan_on(&reader, &id, as_of).unwrap();
        assert_eq!(earlier.paid_through, None);
        assert_eq!(
            earlier.project(0).unwrap().unwrap().scheduled.as_ref(),
            Some(&scheduled)
        );
    }
    let posted = loan_on(&reader, &id, "2026-12-05").unwrap();
    assert_eq!(posted.still_to_pay_minor(), Some(82_875_000));
    let remaining = posted.project(0).unwrap().unwrap().scheduled.unwrap();
    assert_eq!(remaining.next_on, "2027-01-05");
    assert_eq!(remaining.months, 60);
    assert_eq!(remaining.last_on, scheduled.last_on);
    assert_eq!(
        remaining.interest_minor + i128::from(scheduled.next.interest_minor),
        scheduled.interest_minor
    );
    world.ok("entity.trash", json!({"id":id}));
    assert!(loan_on(&reader, &id, "2026-12-05").is_none());
    world.ok("entity.restore", json!({"id":id}));
    assert_eq!(
        loan_on(&reader, &id, "2026-12-05").unwrap().balance_minor,
        posted.balance_minor
    );
}

#[test]
fn the_loan_balance_distinguishes_unavailable_zero_and_live_posted_lines() {
    let world = World::new("money-loan-balance");
    let id = world.made(
        "account.add",
        json!({"title":"Loan","type":"loan","currency":"INR"}),
    );
    let reader = world.reader();
    let today = || loan_on(&reader, &id, "2026-01-06").unwrap();
    setup(&world, &id, today().revision);
    let unknown = today();
    assert_eq!(unknown.still_to_pay_minor(), None);
    assert!(unknown.project(0).unwrap().is_none());
    let missing = world.run(
        "transaction.pay_loan",
        json!({"id":id,"expected_rev":unknown.revision,
        "expected_owed": "1200000.00","posted_on":"2026-01-06"}),
    );
    assert_eq!(missing.status, CommandStatus::Failed);
    world.ok(
        "account.edit",
        json!({"id":id,"expected_rev":unknown.revision,
        "opening": "0.00","opening_on":"2025-12-24"}),
    );
    let paid = today().project(0).unwrap().unwrap();
    assert_eq!(paid.still_to_pay_minor, 0);
    assert!(paid.scheduled.is_none());

    for (day, status) in [
        ("2025-12-24", "posted"),
        ("2026-01-06", "pending"),
        ("2026-01-07", "posted"),
    ] {
        world.ok(
            "transaction.add",
            json!({"account_id":id,"amount": "1.00", "flow": "out","status":status,"posted_on":day}),
        );
    }
    let actual = world.made(
        "transaction.add",
        json!({"account_id":id,"amount": "400.00", "flow": "out","posted_on":"2026-01-06"}),
    );
    for day in ["2025-12-23", "2025-12-24", "2026-01-06", "2026-01-07"] {
        let held = world
            .vault
            .read(|connection| centraid_vault::commands::money::balance_on(connection, &id, day))
            .unwrap();
        assert_eq!(loan_on(&reader, &id, day).unwrap().balance_minor, held);
    }
    assert_eq!(today().still_to_pay_minor(), Some(40_000));
    world.ok("entity.trash", json!({"id":actual}));
    assert_eq!(today().still_to_pay_minor(), Some(0));
}
