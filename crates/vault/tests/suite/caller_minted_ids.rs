//! Caller supplied create identifiers refuse at the gate, before a handler can return a hard error.

use crate::common;

use centraid_vault::Principal;
use centraid_vault::commands::{Command, Registry};
use centraid_vault::{CommandStatus, Vault};
use serde_json::{Value, json};

fn run(
    vault: &Vault,
    registry: &Registry,
    name: &str,
    input: Value,
) -> centraid_vault::CommandOutcome {
    vault
        .execute(
            registry,
            &Principal::owner("phone"),
            &Command::new(name, input),
        )
        .unwrap_or_else(|error| panic!("`{name}` returned an error instead of an outcome: {error}"))
}

#[test]
fn every_caller_minted_create_id_refuses_as_a_sentence() {
    let scratch = common::Scratch::founded("caller-minted-ids").expect("a founded vault");
    let registry = Registry::with_system_commands().expect("the registry");
    let cases = [
        ("account.add", "id", json!({"id": "x"})),
        ("category.add", "id", json!({"id": "x"})),
        ("container.add", "id", json!({"id": "x"})),
        ("document.add", "id", json!({"id": "x"})),
        ("document.add", "id", json!({"id": "x", "sources": []})),
        (
            "document.add",
            "id",
            json!({"id": "x", "body_text": "Words"}),
        ),
        ("event.add", "id", json!({"id": "x"})),
        ("note.add", "id", json!({"id": "x"})),
        ("person.add", "id", json!({"id": "x"})),
        ("person.save", "id", json!({"create": true, "id": "x"})),
        ("photo.add", "id", json!({"id": "x"})),
        ("place.add", "id", json!({"id": "x"})),
        ("workout.add", "id", json!({"id": "x","exercises":[]})),
        ("medicine.add", "id", json!({"id": "x"})),
        ("cycle_day.add", "id", json!({"id": "x"})),
        ("food_entry.add", "id", json!({"id": "x"})),
        ("water.add", "id", json!({"id": "x"})),
        ("measurement.add", "id", json!({"id": "x"})),
        ("transaction.add_repeat", "id", json!({"id": "x"})),
        ("rule.add", "id", json!({"id": "x"})),
        ("task.add", "id", json!({"id": "x"})),
        ("touch.add", "id", json!({"id": "x"})),
        ("transaction.add", "id", json!({"id": "x"})),
        ("workout.add", "id", json!({"id": "x"})),
        ("locker.add_item", "id", json!({"id": "x"})),
    ];

    for (command, field, input) in cases {
        let outcome = run(&scratch.vault, &registry, command, input);
        assert_eq!(outcome.status, CommandStatus::Failed, "{command}");
        assert_eq!(
            outcome.predicate.as_deref(),
            Some("caller_minted_id"),
            "{command}"
        );
        assert!(
            crate::common::said(&outcome)
                .as_deref()
                .is_some_and(|reason| reason.contains(field)),
            "{command} should name `{field}`: {:?}",
            outcome.detail
        );
        assert!(outcome.tables.is_empty(), "{command} made no writes");
    }

    let valid_id = scratch.vault.ids().next();
    let schema_refusal = run(
        &scratch.vault,
        &registry,
        "note.add",
        json!({"id": valid_id}),
    );
    assert_eq!(schema_refusal.status, CommandStatus::Failed);
    assert_eq!(schema_refusal.predicate.as_deref(), Some("schema"));
}

#[test]
fn daily_measurements_accept_only_a_day_and_metric_as_the_key() {
    let scratch = common::Scratch::founded("measurement-composite-id").expect("a founded vault");
    let registry = Registry::with_system_commands().expect("the registry");
    let outcome = run(
        &scratch.vault,
        &registry,
        "measurement.add",
        json!({"id": "2026-03-04:steps", "value": 70.0}),
    );

    assert_eq!(outcome.status, CommandStatus::Failed, "{outcome:?}");
    assert_eq!(outcome.predicate.as_deref(), Some("caller_minted_id"));
    let id = scratch.vault.ids().next();
    for (command, input) in [
        (
            "measurement.add",
            json!({"id":id, "metric":"steps", "day":"2026-03-04", "value":70}),
        ),
        ("measurement.clear", json!({"id":"2026-03-04:steps"})),
        (
            "measurement.clear",
            json!({"id":id, "metric":"steps", "day":"2026-03-04"}),
        ),
    ] {
        let refused = run(&scratch.vault, &registry, command, input);
        assert_eq!(refused.status, CommandStatus::Failed, "{refused:?}");
        assert!(refused.tables.is_empty());
    }
}
