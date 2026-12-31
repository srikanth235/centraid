use super::room_support::{
    change_moment, change_option, change_text, change_text_seq, command, first, key_of, open,
    phone, reader, shown_at, status_of, tap, text,
};
use centraid_core::Handle;
use centraid_domain::apps::money as reads;
use centraid_domain::apps::money::goals::{ENTRIES, GOALS, Goal};
use centraid_domain::read::Args;
use serde_json::json;

fn account(handle: &Handle, title: &str, minor: i64) -> String {
    command(
        handle,
        "account.add",
        json!({"title": title, "type": "savings", "currency": "INR",
               "opening": centraid_vault::commands::money::decimal(minor, "USD"), "opening_on": "2026-11-01"}),
        title,
    )["id"]
        .as_str()
        .expect("account id")
        .to_owned()
}

fn goals(handle: &Handle) -> Vec<Goal> {
    reader(handle)
        .run(&GOALS, &Args::new())
        .expect("goals")
        .rows
}

fn undo(handle: &Handle, shown: &centraid_api_proto::core_v1::RoomShown) {
    let selector = status_of(shown)
        .expect("what was done is said")
        .action_selector_id
        .clone();
    tap(handle, shown.instance, &selector);
}

#[test]
fn a_goal_is_planned_filled_and_emptied_without_moving_any_money() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "money-goal");
    let savings = account(&handle, "HDFC Savings", 6_000_000);
    let page = open(&handle, "money/goals", true);
    assert!(text(&page).contains("Name something"), "{}", text(&page));

    let form = first(tap(&handle, page.instance, "key/add"));
    assert_eq!(key_of(&form), "money/goals/new");
    change_text(&handle, form.instance, "field/title", "Goa trip");
    change_text(&handle, form.instance, "field/target", "80000");
    change_text(&handle, form.instance, "field/starting", "42000");
    change_text(&handle, form.instance, "field/monthly", "9500");
    let filled = first(change_moment(
        &handle,
        form.instance,
        "field/by",
        "2027-03-26",
    ));
    let shown = text(&filled);
    assert!(
        shown.contains("₹9,500 a month for 4 months") && !shown.contains("save_disabled"),
        "{shown}"
    );
    let listed = shown_at(&tap(&handle, form.instance, "form/save"), "money/goals");
    let shown = text(&listed);
    for part in ["Goa trip", "₹42,000", "of ₹80,000", "₹18,000 free to spend"] {
        assert!(shown.contains(part), "no {part}: {shown}");
    }
    let goal = goals(&handle).remove(0);
    assert_eq!(goal.account_id, savings);
    assert_eq!(goal.by_day.as_deref(), Some("2027-03-26"));

    let page = first(tap(&handle, listed.instance, &format!("goal/{}", goal.id)));
    let sheet = first(tap(&handle, page.instance, "goal/add"));
    let ready = text(&sheet);
    assert!(
        ready.contains("9500") && !ready.contains("save_disabled"),
        "{ready}"
    );
    change_text(&handle, sheet.instance, "field/amount", "20000");
    let after = shown_at(
        &tap(&handle, sheet.instance, "form/save"),
        &format!("money/goal/{}", goal.id),
    );
    let shown = text(&after);
    for part in ["₹62,000", "+₹20,000", "Started with", "₹18,000"] {
        assert!(shown.contains(part), "no {part}: {shown}");
    }
    undo(&handle, &after);
    assert_eq!(goals(&handle)[0].saved_minor, 4_200_000);

    let sheet = first(tap(&handle, after.instance, "goal/take"));
    let refused = text(&first(change_text(
        &handle,
        sheet.instance,
        "field/amount",
        "42001",
    )));
    assert!(
        refused.contains("Take out that much or less") && refused.contains("save_disabled"),
        "{refused}"
    );
    change_text_seq(&handle, sheet.instance, "field/amount", 2, "2000");
    tap(&handle, sheet.instance, "form/save");
    let goal = goals(&handle).remove(0);
    assert_eq!(goal.saved_minor, 4_000_000);
    let entries = reader(&handle)
        .run(&ENTRIES, &Args::new().text("id", &goal.id))
        .expect("entries")
        .rows;
    assert_eq!(entries[0].amount_minor, -200_000);
    let written = reader(&handle)
        .run(&reads::TXN_ACTIVITY, &Args::new())
        .expect("activity")
        .rows;
    assert!(written.is_empty(), "a goal writes no transaction");
    command(
        &handle,
        "goal.record",
        json!({"id": goal.id, "entry_id": "01900000-0000-7000-8000-0000000000e1",
               "day": "2026-11-26", "amount": "22000.00", "flow": "in"}),
        "more than it has",
    );
    let held = text(&open(&handle, &format!("money/account/{savings}"), true));
    assert!(
        held.contains("Your goals hold ₹2,000 more than this account has"),
        "{held}"
    );
}

#[test]
fn a_goal_says_what_its_dates_and_entries_allow() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "money-goal-words");
    let savings = account(&handle, "Savings", 100_000_000);
    let add = |id: &str, title: &str, by: Option<&str>, start: i64| {
        command(
            &handle,
            "goal.add",
            json!({"id": id, "title": title, "account_id": savings, "currency": "INR",
                   "target": "120000.00", "by_day": by, "starting": centraid_vault::commands::money::decimal(start, "USD")}),
            title,
        );
    };
    let rainy = "01900000-0000-7000-8000-0000000000d1";
    add(rainy, "Rainy day", None, 0);
    add(
        "01900000-0000-7000-8000-0000000000d2",
        "Camera",
        Some("2027-06-01"),
        3_500_000,
    );
    add(
        "01900000-0000-7000-8000-0000000000d3",
        "Late",
        Some("2026-10-01"),
        2_000_000,
    );
    add(
        "01900000-0000-7000-8000-0000000000d4",
        "Reached",
        None,
        12_000_000,
    );
    add(
        "01900000-0000-7000-8000-0000000000d5",
        "Soon",
        Some("2026-11-30"),
        11_000_000,
    );
    for (entry, day) in [("e1", "2026-10-05"), ("e2", "2026-11-05")] {
        command(
            &handle,
            "goal.record",
            json!({"id": rainy, "entry_id": format!("01900000-0000-7000-8000-0000000000{entry}"),
                   "day": day, "amount": "10000.00", "flow": "in"}),
            entry,
        );
    }
    let page = open(&handle, "money/goals", true);
    let shown = text(&page);
    for part in [
        "No date. You add about ₹10,000 a month",
        "₹12,143 a month reaches it by",
        "has passed. ₹1,00,000 to go",
        "You have reached it.",
        "₹10,000 to go by Mon 30 Nov",
    ] {
        assert!(shown.contains(part), "no {part}: {shown}");
    }
}

#[test]
fn a_goal_is_edited_trashed_and_brought_back() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "money-goal-edit");
    let savings = account(&handle, "Savings", 100_000_000);
    let other = account(&handle, "Fixed deposit", 5_000_000);
    let id = "01900000-0000-7000-8000-0000000000d1";
    command(
        &handle,
        "goal.add",
        json!({"id": id, "title": "Camera", "account_id": savings, "currency": "INR",
               "target": "120000.00", "by_day": "2027-06-01", "starting": "0.00"}),
        "camera",
    );
    let page = open(&handle, &format!("money/goal/{id}"), true);
    let form = first(tap(&handle, page.instance, "menu/edit"));
    change_moment(&handle, form.instance, "field/by", "");
    change_option(&handle, form.instance, "field/account", &other);
    let saved = shown_at(
        &tap(&handle, form.instance, "form/save"),
        &format!("money/goal/{id}"),
    );
    let goal = goals(&handle).remove(0);
    assert_eq!((goal.by_day, goal.account_id), (None, other));
    undo(&handle, &saved);
    let goal = goals(&handle).remove(0);
    assert_eq!(goal.by_day.as_deref(), Some("2027-06-01"));
    assert_eq!(goal.account_id, savings);

    tap(&handle, saved.instance, "menu/trash");
    assert!(goals(&handle).is_empty());
    let trash = text(&open(&handle, "money/trash", true));
    assert!(trash.contains("Camera"), "{trash}");
    let gone = text(&open(&handle, &format!("money/goal/{id}"), true));
    assert!(gone.contains("not here any more"), "{gone}");
}
