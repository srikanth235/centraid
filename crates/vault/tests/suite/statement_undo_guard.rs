//! The unsequenced Undo path applies the same statement-line guard as an explicitly named version.

use crate::common;

use common::world::World;
use serde_json::json;

#[test]
fn undo_without_seq_cannot_revert_a_statement_line() {
    let world = World::new("statement-undo-guard");
    let account = world.ok(
        "account.add",
        json!({ "title": "Everyday", "type": "checking", "currency": "USD" }),
    )["id"]
        .as_str()
        .expect("account id")
        .to_owned();
    let row = |amount_minor, description| {
        json!({
            "external_id": "csv:stable-1",
            "posted_on": "2026-03-02",
            "amount": centraid_vault::commands::money::magnitude(amount_minor, "USD"), "flow": centraid_vault::commands::money::flow(amount_minor),
            "description": description,
            "source": "csv",
            "status": "posted"
        })
    };
    let imported = world.ok(
        "transaction.import",
        json!({ "account_id": account, "rows": [row(-420, "Cafe")] }),
    );
    let id = imported["created_ids"][0]
        .as_str()
        .expect("transaction id")
        .to_owned();
    assert_eq!(
        world.one::<String>("SELECT entered FROM txn WHERE id = ?1", &[&id]),
        "statement"
    );
    world.ok(
        "transaction.import",
        json!({ "account_id": account, "rows": [row(-400, "Cafe revised")] }),
    );
    let revisions = world.one::<i64>("SELECT COUNT(*) FROM revision WHERE entity_id = ?1", &[&id]);

    assert_eq!(
        world.refused("history.undo", json!({ "id": id })),
        "The bank stated this line, so its day, amount and account stay the bank's."
    );
    let named_seq = world.one::<i64>("SELECT MAX(seq) FROM revision WHERE entity_id = ?1", &[&id]);
    assert_eq!(
        world.refused("history.undo", json!({ "id": id, "seq": named_seq })),
        "The bank stated this line, so its day, amount and account stay the bank's.",
        "the named undo of a statement change has the same guard"
    );
    assert_eq!(
        world.one::<i64>("SELECT COUNT(*) FROM revision WHERE entity_id = ?1", &[&id],),
        revisions,
        "a refused undo writes nothing"
    );
    assert_eq!(
        world.one::<i64>(
            "SELECT deleted_at IS NULL FROM entity WHERE id = ?1",
            &[&id]
        ),
        1
    );
}
