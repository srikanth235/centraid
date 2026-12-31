use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use serde_json::{Value, json};

use super::room_support::{change_option, command, first, open, phone, tap, text};

fn account(handle: &Handle, title: &str, currency: &str) -> String {
    id(command(
        handle,
        "account.add",
        json!({"title": title, "type": "checking", "currency": currency}),
        title,
    ))
}

fn id(made: Value) -> String {
    made["id"].as_str().expect("an id").to_owned()
}

struct Spending<'a> {
    handle: &'a Handle,
    made: usize,
}

impl Spending<'_> {
    fn add(&mut self, account: &str, title: &str, day: &str, minor: i64, category: &str) -> String {
        self.made += 1;
        let mut input = json!({"account_id": account, "title": title, "posted_on": day,
            "amount": centraid_vault::commands::money::magnitude(minor, "USD"), "flow": centraid_vault::commands::money::flow(minor), "status": "posted"});
        if !category.is_empty() {
            input["category_id"] = json!(category);
        }
        id(command(
            self.handle,
            "transaction.add",
            input,
            &format!("spend-{}", self.made),
        ))
    }
}

fn categories(handle: &Handle) -> (String, String) {
    let add = |title: &str| {
        id(command(
            handle,
            "category.add",
            json!({"title": title}),
            title,
        ))
    };
    (add("Weekly food"), add("Eating outside"))
}

#[test]
fn a_report_compares_a_period_by_category_and_each_opens_its_own_page() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "money-report");
    let rupees = account(&handle, "Everyday", "INR");
    let other = account(&handle, "Savings", "INR");
    let dollars = account(&handle, "Abroad", "USD");
    let (food, out) = categories(&handle);
    let mut spend = Spending {
        handle: &handle,
        made: 0,
    };
    for (day, minor) in [
        ("2026-04-10", -400_000),
        ("2026-09-03", -300_000),
        ("2026-10-04", -500_000),
        ("2026-11-05", -100_000),
    ] {
        spend.add(&rupees, "FreshMart", day, minor, &food);
    }
    spend.add(&rupees, "Corner Market", "2026-10-09", -100_000, &food);
    spend.add(&rupees, "Cafe", "2026-10-20", -600_000, &out);
    spend.add(&rupees, "Unknown shop", "2026-11-02", -400_000, "");
    spend.add(&dollars, "Taxi", "2026-11-03", -2_000, &out);
    command(
        &handle,
        "transaction.transfer",
        json!({"id": "01900000-0000-7000-8000-0000000000f1", "other_id": "01900000-0000-7000-8000-0000000000f2",
               "account_id": rupees, "to_account_id": other, "posted_on": "2026-11-04", "amount": "90000.00"}),
        "transfer",
    );

    let spending = open(&handle, "money/spending", true);
    let page = first(tap(&handle, spending.instance, "spending/report"));
    let shown = text(&page);
    for part in [
        "₹20,000",
        "400% more than the 6 months before",
        "Weekly food",
        "50%",
        "₹6,000 more than before",
        "Eating outside",
        "None before",
        "1 transaction to file",
        "November so far · ₹5,000",
        "Each currency is counted on its own",
        "Share as a table",
    ] {
        assert!(shown.contains(part), "no {part}: {shown}");
    }
    assert!(
        !shown.contains("₹90,000") && !shown.contains("Taxi"),
        "{shown}"
    );

    let category = first(tap(&handle, page.instance, &format!("category/{food}")));
    let shown = text(&category);
    for part in [
        "₹10,000",
        "₹4,500 in a full month",
        "FreshMart",
        "3 times",
        "Corner Market",
        "Once",
        "Largest",
        "Show all 4",
    ] {
        assert!(shown.contains(part), "no {part}: {shown}");
    }
    let all = text(&first(tap(&handle, category.instance, "payments/all")));
    assert_eq!(all.matches("FreshMart").count(), 3, "{all}");
    let category = open(&handle, &format!("money/report/{food}/INR/6"), true);
    let year = text(&first(change_option(
        &handle,
        category.instance,
        "report/period",
        "12",
    )));
    assert!(year.contains("₹14,000"), "{year}");

    let page = open(&handle, "money/report", true);
    let abroad = text(&first(change_option(
        &handle,
        page.instance,
        "report/currency",
        "USD",
    )));
    assert!(
        abroad.contains("$20.00") && !abroad.contains('₹'),
        "{abroad}"
    );
}

fn shared(handle: &Handle, page: &wire::RoomShown) -> String {
    let answer = tap(handle, page.instance, "key/share");
    let Some(wire::shell_effect::Kind::Share(share)) =
        answer.effects.into_iter().find_map(|effect| effect.kind)
    else {
        panic!("the share sheet was not asked for");
    };
    let item = &share.items[0];
    assert_eq!(item.media_type, "text/csv");
    std::fs::read_to_string(&item.path).expect("the table")
}

#[test]
fn a_shared_table_holds_the_figures_on_the_page() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "money-report-share");
    handle
        .open_own_bytes(dir.path().join("vault.bytes"))
        .expect("byte store");
    let rupees = account(&handle, "Everyday", "INR");
    let (food, out) = categories(&handle);
    let mut spend = Spending {
        handle: &handle,
        made: 0,
    };
    spend.add(&rupees, "FreshMart", "2026-08-10", -100_000, &food);
    spend.add(&rupees, "FreshMart", "2026-10-10", -150_000, &food);
    spend.add(&rupees, "Cafe", "2026-11-10", -50_050, &out);
    let page = open(&handle, "money/report", true);
    change_option(&handle, page.instance, "report/period", "3");
    let table = shared(&handle, &page);
    for line in [
        "Total,2000.50,100% more than the 3 months before",
        "September 2026,0.00",
        "October 2026,1500.00",
        "November 2026 so far,500.50",
        "Weekly food,1500.00,75%,500.00",
        "Eating outside,500.50,25%,",
    ] {
        assert!(table.contains(&format!("{line}\r\n")), "no {line}: {table}");
    }
    let one = open(&handle, &format!("money/report/{food}/INR/3"), true);
    let table = shared(&handle, &one);
    for line in [
        "Weekly food,1 Sep – 26 Nov,INR",
        "October 2026,1500.00",
        "FreshMart,1500.00,1",
        "FreshMart,1500.00,2026-10-10",
    ] {
        assert!(table.contains(&format!("{line}\r\n")), "no {line}: {table}");
    }
}
