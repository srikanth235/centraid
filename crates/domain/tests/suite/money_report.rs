use crate::common::World;
use centraid_domain::apps::money::report::{
    CATEGORY, CategoryReport, Days, LARGEST, OVERVIEW, Overview, ReportError, SPENT, Spending,
    Window, spending_of, spent_args,
};
use centraid_domain::read::{Args, Reader};
use centraid_vault::id::parse_id_bytes;
use rusqlite::{Connection, params};
use serde_json::json;

const FOOD: &str = "category:food.groceries";

fn account(world: &World, currency: &str) -> String {
    world.made(
        "account.add",
        json!({"title": currency, "currency": currency, "type": "checking"}),
    )
}

fn overview(reader: &Reader, window: &Window) -> Overview {
    window
        .overview(
            reader
                .all(&OVERVIEW, &window.args())
                .expect("category groups"),
        )
        .expect("report")
}

fn detail(reader: &Reader, window: &Window, category: Option<&str>) -> CategoryReport {
    window
        .category(
            reader
                .all(&CATEGORY, &window.category_args(category))
                .expect("payee groups"),
        )
        .expect("category report")
}

fn spent(reader: &Reader, bars: &[Days], title: &str, only: Option<&str>) -> Spending {
    let args = spent_args(bars, "USD", title).expect("bars in one view");
    spending_of(reader.all(&SPENT, &args).expect("bars"), bars, only)
}

fn days(from: &str, to: &str) -> Days {
    Days {
        from: from.to_owned(),
        to: to.to_owned(),
    }
}

#[test]
fn monthly_spending_and_category_pages_agree_through_splits_refunds_and_trash() {
    let world = World::new("money-report");
    let usd = account(&world, "USD");
    let eur = account(&world, "EUR");
    let food = |day: &str, title: &str, amount: i64| {
        world.made(
            "transaction.add",
            json!({
                "account_id": usd, "posted_on": day, "amount": centraid_vault::commands::money::magnitude(amount, "USD"), "flow": centraid_vault::commands::money::flow(amount), "title": title,
                "category_id": FOOD
            }),
        )
    };
    food("2025-07-31", "Too early", -80_000);
    food("2025-08-01", "Old shop", -1000);
    world.ok(
        "transaction.add",
        json!({
            "account_id": usd, "posted_on": "2025-10-31", "amount": "10.00", "flow": "out",
            "category_id": "category:health"
        }),
    );
    let split = world.made(
        "transaction.add",
        json!({
            "account_id": usd, "posted_on": "2025-11-01", "amount": "10.00", "flow": "out",
            "title": "Market", "splits": [
                {"category_id": FOOD, "amount": "3.00", "flow": "out"},
                {"category_id": "category:transport", "amount": "5.00", "flow": "out"},
                {"category_id": FOOD, "amount": "2.00", "flow": "out"}
            ]
        }),
    );
    food("2025-11-10", "market", 100);
    let trashed = food("2025-12-01", "Deleted", -5000);
    world.ok("entity.trash", json!({"id": trashed}));
    world.ok(
        "transaction.add",
        json!({
            "account_id": usd, "posted_on": "2025-12-02", "amount": "90.00", "flow": "out",
            "category_id": FOOD, "status": "pending"
        }),
    );
    let out = food("2025-12-03", "Savings", -2000);
    let into = world.made(
        "transaction.add",
        json!({
            "account_id": eur, "posted_on": "2025-12-03", "amount": "18.00", "flow": "in",
            "category_id": FOOD
        }),
    );
    world.ok(
        "transaction.link_transfer",
        json!({"id": out, "other_id": into}),
    );
    world.ok(
        "transaction.add",
        json!({
            "account_id": eur, "posted_on": "2025-12-04", "amount": "24.00", "flow": "out",
            "category_id": FOOD
        }),
    );
    let biggest = food("2026-01-06", "Market", -700);
    food("2026-01-08", "Corner shop", -200);
    for amount in [-100, 9000] {
        world.ok(
            "transaction.add",
            json!({
                "account_id": usd, "posted_on": "2026-01-13", "amount": centraid_vault::commands::money::magnitude(amount, "USD"), "flow": centraid_vault::commands::money::flow(amount)
            }),
        );
    }
    world.ok(
        "transaction.add",
        json!({
            "account_id": usd, "posted_on": "2026-01-13", "amount": "200.00", "flow": "in",
            "category_id": "category:income.pay"
        }),
    );
    food("2026-01-14", "Tomorrow", -8000);

    let window = Window::new("2026-01-13", 3, "USD").expect("three months");
    let reader = world.reader();
    let all = overview(&reader, &window);
    assert_eq!(all.summary.from_day, "2025-11-01");
    assert_eq!(all.summary.to_day, "2026-01-13");
    assert_eq!(all.summary.total_minor, Some(1900));
    assert_eq!(all.summary.previous_minor, Some(2000));
    assert_eq!(all.summary.change_minor, Some(-100));
    assert_eq!(all.summary.change_bp, Some(-500));
    assert_eq!(all.summary.full_month_average_minor, Some(900));
    assert_eq!(
        all.summary
            .months
            .iter()
            .map(|m| (m.month.as_str(), m.total_minor, m.unfinished))
            .collect::<Vec<_>>(),
        [
            ("2025-11", Some(900), false),
            ("2025-12", None, false),
            ("2026-01", Some(1000), true)
        ]
    );
    assert_eq!(all.categories.len(), 3);
    let groceries = &all.categories[0];
    assert_eq!(groceries.category_id.as_deref(), Some(FOOD));
    assert_eq!(groceries.title.as_deref(), Some("Groceries"));
    assert_eq!(groceries.total_minor, 1300);
    assert_eq!(groceries.payment_count, 3);
    assert_eq!(groceries.change_minor, Some(300));
    assert_eq!(groceries.share_bp, Some(6842));
    assert_eq!(all.categories[1].total_minor, 500);
    assert_eq!(all.categories[1].change_minor, None);
    assert_eq!(all.categories[2].category_id, None);
    assert_eq!(all.categories[2].payment_count, 1);

    let one = detail(&reader, &window, Some(FOOD));
    assert_eq!(one.summary.total_minor, Some(groceries.total_minor));
    assert_eq!(one.summary.change_minor, groceries.change_minor);
    assert_eq!(one.summary.full_month_average_minor, Some(400));
    assert_eq!(one.summary.months[1].total_minor, None);
    assert_eq!(one.payment_count, groceries.payment_count);
    assert_eq!(one.payees.len(), 2);
    assert_eq!(one.payees[0].title, "Market");
    assert_eq!(one.payees[0].total_minor, 1100);
    assert_eq!(one.payees[0].payment_count, 2);
    assert_eq!(one.largest.len(), 2);
    assert_eq!(one.largest[0].id, biggest);
    assert_eq!(one.largest[0].amount_minor, 700);
    assert_eq!(one.largest[1].id, split);
    assert_eq!(one.largest[1].amount_minor, 500);
    let months = [
        days("2025-11-01", "2025-11-30"),
        days("2025-12-01", "2025-12-31"),
        days("2026-01-01", "2026-01-13"),
    ];
    let bars = spent(&reader, &months, "", None);
    assert_eq!(Some(bars.total_minor), all.summary.total_minor);
    assert_eq!(bars.bars, [Some(900), None, Some(1000)]);
    assert_eq!(
        bars.top
            .as_ref()
            .map(|(id, _, minor)| (id.as_str(), *minor)),
        Some((FOOD, 1300))
    );
    let food_bars = spent(&reader, &months, "", Some(FOOD));
    assert_eq!(Some(food_bars.total_minor), one.summary.total_minor);
    let weeks = [
        days("2026-01-01", "2026-01-04"),
        days("2026-01-05", "2026-01-11"),
        days("2026-01-12", "2026-01-13"),
    ];
    assert_eq!(
        spent(&reader, &weeks, "", None).bars,
        [None, Some(900), Some(100)]
    );
    assert_eq!(spent(&reader, &months, "MARKET", None).total_minor, 1600);
    let most = |category: &str, title: &str| {
        reader
            .run(
                &LARGEST,
                &Args::new()
                    .text("currency", "USD")
                    .text("title", title)
                    .day("from_day", "2025-11-01")
                    .day("to_day", "2026-01-13")
                    .text("category", category),
            )
            .expect("largest")
            .rows
            .into_iter()
            .next()
    };
    let largest = most(FOOD, "").expect("a payment");
    assert_eq!(
        (largest.id.as_str(), largest.payments),
        (biggest.as_str(), 3)
    );
    assert_eq!(largest.amount_minor, 700);
    let whole = most("", "").expect("a payment");
    assert_eq!(
        (whole.id.as_str(), whole.amount_minor),
        (split.as_str(), 1000)
    );
    assert!(most("", "nowhere").is_none());
    let unfiled = detail(&reader, &window, None);
    assert_eq!(unfiled.summary.total_minor, Some(100));
    assert_eq!(unfiled.largest.len(), 1);
    assert_eq!(unfiled.payees.len(), 1);
    let euro = Window::new("2026-01-13", 3, "EUR").expect("euros");
    assert_eq!(overview(&reader, &euro).summary.total_minor, Some(2400));
    world.ok("entity.restore", json!({"ids": [trashed]}));
    assert_eq!(overview(&reader, &window).summary.total_minor, Some(6900));
    assert_eq!(
        detail(&reader, &window, Some(FOOD)).summary.total_minor,
        Some(6300)
    );
}

#[test]
fn split_payment_count_uses_each_category_net_and_the_full_prior_year() {
    let world = World::new("money-report-offsets");
    let account = account(&world, "USD");
    for (day, amount) in [("2024-03-31", -900), ("2024-04-01", -200)] {
        world.ok(
            "transaction.add",
            json!({"account_id": account, "posted_on": day, "amount": centraid_vault::commands::money::magnitude(amount, "USD"), "flow": centraid_vault::commands::money::flow(amount), "category_id": FOOD}),
        );
    }
    let paid = world.made(
        "transaction.add",
        json!({
            "account_id": account, "posted_on": "2025-04-01", "amount": "1.00", "flow": "out",
            "title": "Shop", "splits": [
                {"category_id": FOOD, "amount": "0.50", "flow": "in"},
                {"category_id": FOOD, "amount": "1.50", "flow": "out"}
            ]
        }),
    );
    world.ok(
        "transaction.add",
        json!({
            "account_id": account, "posted_on": "2025-04-02", "amount": "8.00", "flow": "out",
            "title": "Station", "splits": [
                {"category_id": FOOD, "amount": "3.00", "flow": "out"},
                {"category_id": FOOD, "amount": "3.00", "flow": "in"},
                {"category_id": "category:transport", "amount": "8.00", "flow": "out"}
            ]
        }),
    );
    let reader = world.reader();
    let window = Window::new("2026-03-31", 12, "USD").expect("year");
    let all = overview(&reader, &window);
    assert_eq!(all.summary.total_minor, Some(900));
    assert_eq!(all.summary.previous_minor, Some(200));
    assert_eq!(all.categories[1].payment_count, 1);
    let groceries = detail(&reader, &window, Some(FOOD));
    assert_eq!(groceries.summary.total_minor, Some(100));
    assert_eq!(groceries.summary.change_minor, Some(-100));
    assert_eq!(groceries.payment_count, 1);
    assert_eq!(groceries.payees.len(), 1);
    assert_eq!(groceries.largest.len(), 1);
    assert_eq!(groceries.largest[0].id, paid);
    assert_eq!(groceries.largest[0].amount_minor, 100);
}

#[test]
fn empty_periods_exact_refunds_and_an_unfinished_month_stay_distinct() {
    let world = World::new("money-report-empty");
    let account = account(&world, "USD");
    let reader = world.reader();
    for months in [1, 3, 6, 12] {
        let window = Window::new("2024-02-29", months, "USD").expect("valid range");
        let report = overview(&reader, &window);
        assert_eq!(report.summary.months.len(), months);
        assert_eq!(report.summary.total_minor, None);
        assert_eq!(report.summary.change_minor, None);
        assert_eq!(report.summary.full_month_average_minor, None);
        assert!(report.categories.is_empty());
        let category = detail(&reader, &window, Some(FOOD));
        assert_eq!(category.summary, report.summary);
        assert!(category.largest.is_empty() && category.payees.is_empty());
    }
    assert!(matches!(
        Window::new("2026-02-29", 3, "USD"),
        Err(ReportError::Day)
    ));
    assert!(matches!(
        Window::new("2026-02-28", 2, "USD"),
        Err(ReportError::Months)
    ));
    assert!(matches!(
        Window::new("2026-02-28", 1, ""),
        Err(ReportError::Currency)
    ));
    for amount in [-300, 300] {
        world.ok(
            "transaction.add",
            json!({
                "account_id": account, "posted_on": "2024-02-29", "amount": centraid_vault::commands::money::magnitude(amount, "USD"), "flow": centraid_vault::commands::money::flow(amount),
                "category_id": FOOD, "title": "Refunded"
            }),
        );
    }
    let february = Window::new("2024-02-29", 1, "USD").expect("leap month");
    let report = overview(&reader, &february);
    assert_eq!(report.summary.total_minor, Some(0));
    assert_eq!(report.summary.previous_minor, None);
    assert_eq!(report.summary.full_month_average_minor, None);
    assert_eq!(report.categories[0].share_bp, None);
    world.ok(
        "transaction.add",
        json!({
            "account_id": account, "posted_on": "2024-03-01", "amount": "1.00", "flow": "out",
            "category_id": FOOD
        }),
    );
    let march = Window::new("2024-03-01", 1, "USD").expect("month");
    let report = overview(&reader, &march);
    assert_eq!(report.summary.change_minor, Some(100));
    assert_eq!(report.summary.change_bp, None);
    let six = Window::new("2024-03-01", 6, "USD").expect("six months");
    assert_eq!(
        overview(&reader, &six).summary.full_month_average_minor,
        Some(0)
    );
}

#[test]
fn reports_group_eighteen_thousand_lines_before_paging_and_break_payment_ties_by_day_and_id() {
    let world = World::new("money-report-volume");
    let account = account(&world, "USD");
    let connection = Connection::open(world.vault.path()).expect("fixture connection");
    connection
        .pragma_update(None, "foreign_keys", "ON")
        .expect("foreign keys");
    let tx = connection
        .unchecked_transaction()
        .expect("fixture transaction");
    tx.execute_batch(
        "WITH RECURSIVE series(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM series WHERE i < 18000)
         INSERT INTO entity(id,kind,title,created_at,updated_at)
         SELECT CAST(printf('%016d',i) AS BLOB), 'transaction', printf('Shop %03d', i % 450), 1, 1 FROM series;"
    ).expect("transaction entities");
    tx.execute(
        "INSERT INTO txn(id,account_id,posted_on,amount_minor)
         SELECT id,?1,'2026-03-01',-100 FROM entity WHERE kind='transaction'",
        [parse_id_bytes(&account).expect("account id")],
    )
    .expect("statement lines");
    tx.execute(
        "INSERT INTO txn_split(txn_id,position,category_id,amount_minor)
         SELECT id,1,?1,-100 FROM txn",
        params![parse_id_bytes(FOOD).expect("category id")],
    )
    .expect("category splits");
    tx.commit().expect("fixture committed");
    drop(connection);
    let window = Window::new("2026-03-10", 12, "USD").expect("year");
    let reader = world.reader();
    for (decl, index) in [
        (&OVERVIEW.decl, "txn_split_by_category"),
        (&CATEGORY.decl, "entity_by_title_nocase"),
    ] {
        let inspection = reader.inspect(decl).expect("registered report plan");
        assert!(inspection.findings.is_empty(), "{:?}", inspection.plan);
        for name in [index, "txn_by_day", "account_by_currency"] {
            assert!(
                inspection
                    .plan
                    .iter()
                    .any(|line| line.detail.contains(name)),
                "{name}: {:?}",
                inspection.plan
            );
        }
    }
    let before = reader.answered();
    let all = overview(&reader, &window);
    assert_eq!(reader.answered() - before, 1);
    assert_eq!(all.summary.total_minor, Some(1_800_000));
    assert_eq!(all.categories.len(), 1);
    assert_eq!(all.categories[0].payment_count, 18_000);
    let before = reader.answered();
    let one = detail(&reader, &window, Some(FOOD));
    assert_eq!(reader.answered() - before, 3);
    assert_eq!(one.summary, all.summary);
    assert_eq!(one.payment_count, 18_000);
    assert_eq!(one.payees.len(), 450);
    for (index, payee) in one.payees.iter().enumerate() {
        assert_eq!(payee.title, format!("Shop {index:03}"));
        assert_eq!(payee.payment_count, 40);
        assert_eq!(payee.total_minor, 4000);
    }
    assert_eq!(one.largest.len(), 2);
    for (payment, n) in one.largest.iter().zip([18_000, 17_999]) {
        let id = centraid_vault::id::format_id_bytes(format!("{n:016}").as_bytes()).expect("id");
        assert_eq!(payment.id, id);
    }
}
