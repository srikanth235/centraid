//! The gate end to end: authority, the gate order, what a refusal leaves, `ctx.touch`.
//!
//! The shared verbs' own behaviour is `shared_verbs.rs`; this is what is true
//! of every command, whichever it is.

use crate::common;

use centraid_vault::commands::{
    CommandCondition, CommandCtx, CommandDefinition, Idempotency, Registry,
};
use centraid_vault::{Command, CommandStatus, Principal, Vault, VaultError};

fn registry() -> Registry {
    Registry::with_system_commands().expect("the system registry builds")
}

fn owner() -> Principal {
    Principal::owner("phone")
}

fn run(
    vault: &Vault,
    registry: &Registry,
    name: &str,
    input: serde_json::Value,
) -> centraid_vault::CommandOutcome {
    vault
        .execute(registry, &owner(), &Command::new(name, input))
        .unwrap_or_else(|error| panic!("`{name}` did not run: {error}"))
}

#[test]
fn the_registry_carries_the_shared_verbs_and_the_plugged_modules_and_nothing_else() {
    let registry = registry();
    let names = registry.names();
    let required = [
        "entity.retitle",
        "entity.move",
        "entity.trash",
        "entity.restore",
        "entity.purge",
        "entity.empty_trash",
        "tag.add",
        "tag.remove",
        "flag.set",
        "flag.clear",
        "edge.add",
        "edge.remove",
        "edge.move",
        "link.add",
        "link.remove",
        "link.add_mention",
        "link.remove_mention",
        "container.add",
        "container.edit",
        "blob.stage",
        "blob.collect",
        "derivative.write",
        "derivative.drop",
        "follow.stop",
        "follow.take_stated",
        "history.undo",
        "note.add",
        "note.edit",
        "vault.rename",
        "reminder.add",
        "reminder.remove",
        "locker.add_item",
        "locker.set_field",
        "person.merge",
        "follow.contacts",
        "follow.calendar",
        "follow.files",
        "follow.health",
        "follow.statement",
        "locker.mark_used",
        "note.restore_version",
        "event.add",
        "event.edit",
        "event.cancel",
        "event.respond",
        "event.edit_occurrence",
        "task.add",
        "task.edit",
        "task.organize",
        "task.complete",
        "task.reopen",
        "task.cancel",
        "document.add",
        "document.edit",
        "document.edit_pdf",
        "document.set_signature",
        "document.replace",
        "document.restore_version",
        "photo.add",
        "photo.edit",
        "album.set_cover",
        "place.add",
        "place.locate",
        "account.add",
        "account.edit",
        "account.remember_layout",
        "txn.categorize",
        "txn.link_transfer",
        "txn.unlink_transfer",
        "event.set_new_alerts",
        "budget.set",
        "checkpoint.add",
        "category.add",
        "rule.add",
        "rule.edit",
        "rule.delete",
        "rule.apply",
        "measurement.record",
        "measurement.add",
        "measurement.clear",
        "measurement.edit",
        "health.import",
        "medicine.add",
        "medicine.edit",
        "medicine.record",
        "cycle_day.add",
        "cycle_day.edit",
        "food_entry.add",
        "food_entry.edit",
        "water.add",
        "water.remove",
        "water.restore",
        "workout.add",
        "workout.edit",
        "widget.add",
        "widget.edit",
        "thread.save_turn",
        "thread.revise_reply",
        "thread.settle_proposal",
        "task_list.section_add",
        "task_list.section_edit",
        "task_list.section_remove",
    ];
    for expected in required {
        assert!(names.contains(&expected), "`{expected}` is not registered");
        let command = registry.get(expected).expect("registered");
        assert_eq!(
            command.definition.owner_schema,
            expected.split_once('.').unwrap().0,
            "{expected}"
        );
    }
    for retired in [
        "container.style",
        "container.move",
        "account.set_opening",
        "photo.set_place",
        "budget.set_carry",
        "workout.log",
        "workout.save",
        "reading.log",
        "reading.remove",
        "reading.restore",
    ] {
        assert!(!names.contains(&retired), "`{retired}` still registered");
    }
    // A per-kind verb belongs to its app; an app's schema joins this list with its commands;
    // `vault` is the singleton's own.
    for name in names.iter().filter(|name| !required.contains(name)) {
        let schema = name.split('.').next().unwrap_or_default();
        assert!(
            [
                "entity",
                "tag",
                "flag",
                "edge",
                "link",
                "container",
                "blob",
                "derivative",
                "history",
                "follow",
                "vault",
                "note",
                "thread",
                "reminder",
                "alert",
                "event",
                "task",
                "task_list",
                "task_filter",
                "person",
                "touch",
                "goal",
                "account",
                "txn",
                "category",
                "concept",
                "budget",
                "checkpoint",
                "rule",
                "health",
                "medicine",
                "cycle_day",
                "food_entry",
                "measurement",
                "reading",
                "workout",
                "workout_kind",
                "locker",
                "document",
                "photo",
                "album",
                "place",
            ]
            .contains(&schema)
                || matches!(*name, "water.add" | "water.remove" | "water.restore"),
            "`{name}` is not a shared verb or Locker's"
        );
    }
    // Every schema compiles and refuses an unlisted property: the door takes
    // nothing it did not name.
    for name in &names {
        let schema = registry.get(name).expect("registered").schema();
        assert_eq!(schema["type"], "object", "{name}");
        assert_eq!(schema["additionalProperties"], false, "{name}");
    }
}

#[test]
fn a_command_executes_and_reports_the_tables_it_changed() {
    let scratch = common::Scratch::founded("executes").expect("a vault");
    let registry = registry();
    // The first member item also stamps `vault.first_member_item_at`; measure an ordinary commit.
    run(
        &scratch.vault,
        &registry,
        "container.add",
        serde_json::json!({"kind": "notebook", "title": "First"}),
    );
    let outcome = run(
        &scratch.vault,
        &registry,
        "container.add",
        serde_json::json!({"kind": "notebook", "title": "Recipes"}),
    );
    assert_eq!(
        outcome.status,
        CommandStatus::Executed,
        "{:?}",
        outcome.detail
    );
    // The census names the model's tables and the kind a search should look at again, never the
    // action keys, the write counter or an index table.
    assert_eq!(outcome.tables, ["entity", "grouping", "search:notebook"]);
    assert!(outcome.reason.is_none() && !outcome.replayed);
}

#[test]
fn a_failed_precondition_refuses_with_a_sentence_and_writes_nothing() {
    let scratch = common::Scratch::founded("refuse").expect("a vault");
    let registry = registry();
    let outcome = run(
        &scratch.vault,
        &registry,
        "entity.retitle",
        serde_json::json!({"id": "nothing-here", "title": "X"}),
    );
    assert_eq!(outcome.status, CommandStatus::Failed);
    assert_eq!(outcome.predicate.as_deref(), Some("title_is_changeable"));
    assert_eq!(
        crate::common::said(&outcome).as_deref(),
        Some("there is nothing with the id `nothing-here`")
    );
    assert!(outcome.tables.is_empty(), "{:?}", outcome.tables);
}

#[test]
fn a_malformed_input_is_refused_by_the_schema() {
    let scratch = common::Scratch::founded("schema").expect("a vault");
    let registry = registry();
    let outcome = run(
        &scratch.vault,
        &registry,
        "entity.retitle",
        serde_json::json!({"id": "x", "title": 7}),
    );
    assert_eq!(outcome.status, CommandStatus::Failed);
    assert_eq!(outcome.predicate.as_deref(), Some("schema"));
    assert!(outcome.tables.is_empty(), "{:?}", outcome.tables);
}

#[test]
fn an_unknown_command_is_an_error() {
    let scratch = common::Scratch::founded("unknown").expect("a vault");
    let error = scratch
        .vault
        .execute(
            &registry(),
            &owner(),
            &Command::new("not.registered", serde_json::json!({})),
        )
        .expect_err("not registered");
    assert!(matches!(error, VaultError::UnknownCommand { .. }));
}

/// A handler that errors rolls the command's writes back and leaves nothing behind.
#[test]
fn a_handler_that_errors_rolls_back_and_leaves_nothing() {
    let scratch = common::Scratch::founded("failed").expect("a vault");
    let registry = registry();
    // A 64-character hash that is not hex passes the schema and fails in the handler.
    let outcome = scratch.vault.execute(
        &registry,
        &owner(),
        &Command::new(
            "blob.stage",
            serde_json::json!({"hash": "z".repeat(64), "size": 1}),
        ),
    );
    let error = outcome.expect_err("the handler refused");
    assert!(
        matches!(error, VaultError::InvalidInput { .. }),
        "{error:?}"
    );
    assert!(error.to_string().contains("64 lowercase hex"), "{error}");
    let blobs: i64 = scratch
        .vault
        .read(|connection| {
            Ok(connection.query_row("SELECT COUNT(*) FROM blob", [], |row| row.get(0))?)
        })
        .expect("counts");
    assert_eq!(blobs, 0);
}

fn touch_twice(ctx: &CommandCtx<'_, '_>) -> centraid_vault::Result<serde_json::Value> {
    let id = ctx.required_str("id")?;
    ctx.touch(id)?;
    ctx.touch(id)?;
    Ok(serde_json::json!({}))
}

fn touch_nothing(ctx: &CommandCtx<'_, '_>) -> centraid_vault::Result<serde_json::Value> {
    ctx.touch("no-such-entity")?;
    Ok(serde_json::json!({}))
}

fn definition(
    name: &'static str,
    handler: fn(&CommandCtx<'_, '_>) -> centraid_vault::Result<serde_json::Value>,
) -> CommandDefinition {
    CommandDefinition::plain(
        name,
        "probe",
        r#"{"type":"object","additionalProperties":true}"#,
        Idempotency::Idempotent,
        &[] as &[CommandCondition],
        handler,
    )
}

/// `ctx.touch` stamps `updated_at` however often it is called in a commit, and puts the entity on
/// the list the index is rebuilt from.
#[test]
fn touch_stamps_the_entity_and_an_unknown_entity_is_an_error() {
    let scratch = common::Scratch::founded("touch").expect("a vault");
    let mut registry = Registry::new();
    registry
        .register(definition("probe.touch_twice", touch_twice))
        .expect("registers");
    registry
        .register(definition("probe.touch_nothing", touch_nothing))
        .expect("registers");
    let note = common::insert_note(&scratch.vault, "Holiday").expect("a note");
    let stamp = |scratch: &common::Scratch| -> String {
        scratch
            .vault
            .read(|connection| {
                Ok(connection.query_row(
                    "SELECT updated_at FROM entity WHERE id = ?1",
                    [common::bind_param(&note)],
                    common::first_column,
                )?)
            })
            .expect("reads")
    };
    let born = stamp(&scratch);
    scratch.clock.advance_ms(60_000);
    run(
        &scratch.vault,
        &registry,
        "probe.touch_twice",
        serde_json::json!({"id": note}),
    );
    let touched = stamp(&scratch);
    assert_ne!(touched, born);
    assert_eq!(touched, scratch.vault.clock().now_text());
    scratch.clock.advance_ms(60_000);
    run(
        &scratch.vault,
        &registry,
        "probe.touch_twice",
        serde_json::json!({"id": note}),
    );
    assert_ne!(
        stamp(&scratch),
        touched,
        "the next commit is the next change"
    );

    let error = scratch
        .vault
        .execute(
            &registry,
            &owner(),
            &Command::new("probe.touch_nothing", serde_json::json!({})),
        )
        .expect_err("there is nothing to touch");
    assert!(error.to_string().contains("nothing to touch"), "{error}");
}

#[test]
fn a_duplicate_registration_and_a_misnamed_command_are_refused() {
    let mut registry = Registry::new();
    registry
        .register(definition("probe.touch_twice", touch_twice))
        .expect("registers");
    assert!(
        registry
            .register(definition("probe.touch_twice", touch_twice))
            .is_err()
    );
    assert!(
        registry
            .register(definition("other.touch_twice", touch_twice))
            .is_err()
    );
}
