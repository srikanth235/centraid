use crate::common::World;
use centraid_domain::apps::money::{self, repeats::*};
use centraid_domain::read::Args;
use serde_json::json;
use std::collections::BTreeSet;

#[test]
fn repeat_lists_are_keyset_pages_and_a_window_never_has_more_than_a_year_of_days() {
    let world = World::new("money-repeat-pages");
    let account = world.made(
        "account.add",
        json!({"title":"Everyday","type":"checking","currency":"USD"}),
    );
    let mut ids = BTreeSet::new();
    for i in 0..109 {
        let id = world.vault.ids().next();
        world.ok(
            "transaction.add_repeat",
            json!({"id":id,"account_id":account,
            "term":{"mode":"ask","starts_on":"2025-01-31","rrule":"FREQ=MONTHLY",
                    "payment":{"title":format!("Expense {i}"),"amount": "9.90", "flow": "out"}}}),
        );
        ids.insert(id);
    }
    let skipped = ids.first().unwrap();
    world.ok(
        "transaction.respond_repeat",
        json!({"id":skipped,"expected_rev":1,"day":"2025-02-28","decision":"skip"}),
    );
    let reader = world.reader();
    for decl in [&REPEATS.decl, &REPEAT_DUE.decl] {
        let inspection = reader.inspect(decl).unwrap();
        assert!(
            inspection.findings.is_empty(),
            "{:?} {:?}",
            inspection.findings,
            inspection.plan
        );
    }
    let start = reader.answered();
    let mut cursor = None;
    let mut received = Vec::new();
    loop {
        let page = repeat_due(&reader, "2025-01-01", "2025-12-31", cursor.as_deref()).unwrap();
        assert!(page.rows.len() <= 50);
        for row in page.rows {
            assert_eq!(
                row.days.len(),
                if row.repeat.id == *skipped { 11 } else { 12 }
            );
            assert_eq!(
                row.repeat.next_three("2025-01-01"),
                ["2025-01-31", "2025-02-28", "2025-03-31"]
            );
            received.push(row.repeat.id);
        }
        cursor = page.next;
        if cursor.is_none() {
            break;
        }
    }
    assert_eq!(reader.answered() - start, 3);
    assert_eq!(received, ids.into_iter().collect::<Vec<_>>());
    assert!(repeat_due(&reader, "2024-01-01", "2025-01-01", None).is_err());
    assert_eq!(reader.all(&REPEATS, &Args::new()).unwrap().len(), 109);
    world.ok("entity.trash", json!({"id":account}));
    assert!(reader.all(&REPEATS, &Args::new()).unwrap().is_empty());
}

#[test]
fn only_confirmation_clears_expected_and_a_linked_bill_remains_the_alert() {
    let world = World::new("money-repeat-expected");
    let account = world.made(
        "account.add",
        json!({"title":"Card","type":"credit_card","currency":"INR"}),
    );
    let id = world.vault.ids().next();
    let result = world.ok(
        "transaction.add_repeat",
        json!({"id":id,"account_id":account,
        "term":{"mode":"auto","starts_on":"2026-01-01","rrule":"FREQ=MONTHLY",
                "payment":{"title":"Music","amount": "149.00", "flow": "out"}}}),
    );
    let hand = result["added"][0]["txn_id"].as_str().unwrap();
    let reader = world.reader();
    let detail = || {
        reader
            .run(&money::TXN_BY_ID, &Args::new().text("id", hand))
            .unwrap()
            .rows
            .remove(0)
    };
    assert!(detail().expected);
    assert!(reader.run(&money::TXN_ACTIVITY, &Args::new()).unwrap().rows[0].expected);
    world.ok("follow.statement",json!({
        "origin":{"ref":account,"fills":account,"label":"Card"},
        "records":[{"external_id":"csv:music","fields":{"title":"MUSIC LTD","posted_on":"2026-01-02",
            "amount": "149.00", "flow": "out","line":{"memo":"Membership","imported_from":"csv"}}}]
    }));
    let rows = reader.run(&money::TXN_ACTIVITY, &Args::new()).unwrap().rows;
    assert_eq!(rows.len(), 2);
    assert_eq!(rows.iter().filter(|r| r.expected).count(), 1);
    let statement = &rows.iter().find(|r| r.entered == "statement").unwrap().id;
    world.ok(
        "transaction.dismiss_match",
        json!({"hand_id":hand,"statement_id":statement}),
    );
    assert!(detail().expected);
    world.ok(
        "task.add",
        json!({"title":"Pay Music","due":"2026-02-01","reminders":[1440],
        "capture":{"tags":["bill"],"links":[statement]}}),
    );
    world.ok(
        "transaction.add_repeat",
        json!({"id":world.vault.ids().next(),"account_id":account,"source_id":statement,
        "term":{"mode":"ask","starts_on":"2026-02-01","rrule":"FREQ=MONTHLY",
                "payment":{"title":"Music","amount": "149.00", "flow": "out"}}}),
    );
    world.ok(
        "transaction.confirm_match",
        json!({"hand_id":hand,"statement_id":statement}),
    );
    assert!(!detail().expected);
    assert_eq!(detail().entered, "statement");
    assert_eq!(
        reader
            .run(&money::TXN_ACTIVITY, &Args::new())
            .unwrap()
            .rows
            .len(),
        1
    );
    let plans = repeat_due(&reader, "2026-02-01", "2026-02-28", None)
        .unwrap()
        .rows;
    assert_eq!(plans.len(), 1);
    assert_eq!(plans[0].repeat.source_id.as_deref(), Some(hand));
    assert_eq!(plans[0].repeat.revision, 2);
    assert!(plans[0].linked_bill_days.contains("2026-02-01"));
}
