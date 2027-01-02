use crate::common;

use centraid_domain::apps::money;
use centraid_domain::read::Args;
use common::World;
use serde_json::json;

#[test]
fn category_and_rule_form_reads_are_live_primary_key_lookups() {
    let world = World::new("money-by-id");
    let category = world
        .reader()
        .run(
            &money::CATEGORY_BY_ID,
            &Args::new().text("id", "category:food"),
        )
        .expect("seed category lookup")
        .rows
        .into_iter()
        .next()
        .expect("seed category exists");
    assert_eq!(category.id, "category:food");

    let rule_id = world.made(
        "rule.add",
        json!({
            "match_mode": "contains",
            "match_text": "coffee",
            "category_id": category.id,
        }),
    );
    let reader = world.reader();
    let rule = reader
        .run(&money::RULE_BY_ID, &Args::new().text("id", &rule_id))
        .expect("rule lookup")
        .rows
        .into_iter()
        .next()
        .expect("rule exists");
    assert_eq!(rule.id, rule_id);
    assert_eq!(rule.category_id.as_deref(), Some(category.id.as_str()));

    for declaration in [money::CATEGORY_BY_ID.decl, money::RULE_BY_ID.decl] {
        let plan = reader.inspect(&declaration).expect("query plan prepares");
        assert!(
            plan.findings.is_empty(),
            "{}: {:?}; plan: {:?}",
            declaration.name,
            plan.findings,
            plan.plan
        );
    }
}
