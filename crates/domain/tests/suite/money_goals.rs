use crate::common::World;
use centraid_domain::{
    apps::money::goals::{ENTRIES, GOALS, HELD},
    read::Args,
};
use serde_json::{Value, json};

fn account(world: &World, currency: &str) -> String {
    world.made("account.add",json!({"title":format!("Wallet {}",world.vault.ids().next()),"type":"checking","currency":currency,"opening_on":"2026-10-01","opening": "10.00"}))
}

fn plan(world: &World, account: &str) -> Value {
    json!({"id":world.vault.ids().next(),"parent_id":account,"title":"Road trip","currency":"USD","by_day":"2027-03-01","target": "800.00","starting": "420.00","monthly": "50.00"})
}

fn held(world: &World, account: &str) -> Option<i64> {
    world
        .reader()
        .all(&HELD, &Args::new().text("account", account))
        .expect("account goals")[0]
}

#[test]
fn holds_more_than_the_balance_and_keeps_goals_separate_from_payments() {
    let w = World::new("goals");
    let home = account(&w, "USD");
    let other = account(&w, "USD");
    assert_eq!(held(&w, &home), None);
    let mut data = plan(&w, &home);
    let id = w.made("goal.add", data.clone());
    let row = w
        .reader()
        .all(&GOALS, &Args::new())
        .expect("goals")
        .remove(0);
    assert_eq!(row.monthly_needed_minor("2026-11-01"), Some(9500));
    assert_eq!(row.still_to_go_minor(), 38000);
    assert_eq!(row.monthly_minor, Some(5000));
    assert_eq!(held(&w, &home), Some(42000));
    let entry = json!({"id":id,"entry_id":w.vault.ids().next(),"day":"2026-11-21","amount": "30.00", "flow": "in","expected_rev":row.edit_version});
    w.ok("goal.record", entry.clone());
    assert!(w.run("goal.record", entry).reason.is_some());
    let mut second = plan(&w, &home);
    second["starting"] = json!("20.00");
    second["title"] = json!("Bike");
    let bike = w.made("goal.add", second);
    assert_eq!(held(&w, &home), Some(47000));
    w.ok(
        "goal.record",
        json!({"id":id,"entry_id":w.vault.ids().next(),"day":"2026-11-23","amount": "25.01", "flow": "out"}),
    );
    let rows = w
        .reader()
        .all(&ENTRIES, &Args::new().text("id", &id))
        .expect("entries");
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].amount_minor, -2501);
    assert_eq!(held(&w, &home), Some(44499));
    let reader = w.reader();
    let row = reader.all(&GOALS, &Args::new()).expect("goals").remove(1);
    assert_eq!(row.monthly_needed_minor("2026-11-10"), Some(9376));
    assert_eq!(row.monthly_needed_minor("2027-03-10"), Some(37501));
    assert_eq!(
        w.vault
            .read(|db| Ok(db.query_row("SELECT COUNT(*) FROM txn", [], |r| r.get::<_, i64>(0))?))
            .expect("transaction count"),
        0
    );
    data["parent_id"] = json!(other);
    data["target"] = json!("400.00");
    data["by_day"] = Value::Null;
    data.as_object_mut().unwrap().remove("monthly");
    data["expected_rev"] = json!(row.edit_version);
    w.ok("goal.edit", data.clone());
    assert!(w.run("goal.edit", data).reason.is_some());
    let changed = reader.all(&GOALS, &Args::new()).expect("changed").remove(1);
    assert_eq!(changed.still_to_go_minor(), 0);
    assert_eq!(changed.monthly_needed_minor("2026-11-10"), None);
    assert_eq!(changed.monthly_minor, None);
    assert_eq!(held(&w, &other), Some(42499));
    assert_eq!(held(&w, &home), Some(2000));
    w.ok("entity.trash", json!({"id":bike}));
    assert_eq!(held(&w, &home), None);
    w.ok("entity.restore", json!({"id":bike}));
    w.ok("entity.trash", json!({"id":other}));
    assert_eq!(held(&w, &other), None);
    w.ok("entity.restore", json!({"id":other}));
    assert_eq!(held(&w, &other), Some(42499));
}

#[test]
fn invalid_dates_currency_and_overdraw_cannot_change_a_goal() {
    let w = World::new("goal-refuse");
    let home = account(&w, "USD");
    let foreign = account(&w, "EUR");
    for (key, value) in [
        ("title", json!("  ")),
        ("currency", json!("EUR")),
        ("starting", json!("-0.01")),
        ("target", json!("0.00")),
        ("monthly", json!("-0.10")),
        ("by_day", json!("2027-02-29")),
    ] {
        let mut input = plan(&w, &home);
        input[key] = value;
        assert!(w.run("goal.add", input).reason.is_some(), "{key}");
    }
    let mut saved = plan(&w, &home);
    let id = w.made("goal.add", saved.clone());
    saved["parent_id"] = json!(foreign);
    saved["currency"] = json!("EUR");
    assert!(w.run("goal.edit", saved).reason.is_some());
    for value in [0, -42001, i64::MAX] {
        let input = json!({"id":id,"entry_id":w.vault.ids().next(),"amount": centraid_vault::commands::money::magnitude(value, "USD"), "flow": centraid_vault::commands::money::flow(value),"day":"2026-11-01"});
        assert!(w.run("goal.record", input).reason.is_some());
    }
    assert_eq!(held(&w, &home), Some(42000));
    assert_eq!(held(&w, &foreign), None);
}

#[test]
fn three_years_of_deposits_page_without_counting_the_opening_twice() {
    use centraid_vault::id::parse_id_bytes;
    let w = World::new("goal-volume");
    let home = account(&w, "USD");
    let db = rusqlite::Connection::open(w.vault.path()).expect("fixture");
    db.pragma_update(None, "foreign_keys", "ON").unwrap();
    let tx = db.unchecked_transaction().unwrap();
    tx.execute(
        "WITH RECURSIVE s(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM s WHERE i<101)
         INSERT INTO entity(id,kind,title,parent_id,parent_kind,created_at,updated_at)
         SELECT CAST(printf('%016d',i) AS BLOB),'goal','Travel',?1,'account',1,1 FROM s",
        [parse_id_bytes(&home).unwrap()],
    )
    .unwrap();
    tx.execute_batch(
        "INSERT INTO goal(id,target_minor,starting_minor) SELECT id,20000,500 FROM entity WHERE kind='goal';
         WITH RECURSIVE s(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM s WHERE i<180)
         INSERT INTO goal_entry(goal_id,entry_id,day,amount_minor)
         SELECT g.id,CAST(printf('%016d',i) AS BLOB),date('2024-01-01',printf('+%d day',6*i)),10 FROM goal g CROSS JOIN s;"
    ).unwrap();
    tx.commit().unwrap();
    let reader = w.reader();
    let before = reader.answered();
    let all = reader.all(&GOALS, &Args::new()).unwrap();
    assert_eq!(all.len(), 101);
    assert_eq!(reader.answered() - before, 3);
    assert!(all.iter().all(|g| g.saved_minor == 2300));
    assert!(all.windows(2).all(|pair| pair[0].id < pair[1].id));
    let before = reader.answered();
    let entries = reader
        .all(&ENTRIES, &Args::new().text("id", &all[0].id))
        .unwrap();
    assert_eq!(entries.len(), 180);
    assert_eq!(reader.answered() - before, 4);
    assert!(entries.windows(2).all(|pair| pair[0].day > pair[1].day));
    assert_eq!(held(&w, &home), Some(232300));
}
