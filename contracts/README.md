# Shared contracts

These files define the database baseline and the expected behavior shared across Rust, Android and iOS. Check the source of each fixture before editing it. Regenerate derived files from their producers. Review changes to expected results independently of the implementation being tested.

## Changing the vault schema

Centraid is pre-v0. Edit the [vault baseline](migrations/001_baseline.sql) directly. The [index baseline](migrations/index/001_index.sql) describes a separate, rebuildable database. [`999_fails.sql`](migrations/999_fails.sql) is a test input.

The [format check](../crates/vault/src/format.rs) ties the schema digest to a freshly created vault. Review and update the digest when the schema changes. From the repository root, regenerate the affected snapshots and check the diff.

```sh
cargo run --locked -p centraid-vault --bin export-ladder-ddl > contracts/schema/vault-ddl.sql
cargo run --locked -p centraid-vault --bin export-commands > contracts/schema/vault-commands.txt
cargo test --locked -p centraid-vault --test suite -- ladder_ddl:: command_list:: format_identity::
git diff -- contracts/schema
```

## Other contracts

| Area | What to check |
| --- | --- |
| [Assistant](assist/README.md) | How Chat reaches registered actions, including handoffs. |
| [Backup](backup/spec.md) | [States](backup/states.json), [verification controls](backup/check-controls.json) and [test scenarios](backup/tests.md). |
| [Cryptography](crypto) | Identity, signing and [sealed backup object vectors](../crates/media/README.md). |
| [Notifications](notify/reconcile-cases.json) | Reconciliation of desired and scheduled notifications. |
| [Photos](photos/edit-render.json) | A small picture, several edits, and the pixels each phone must make of them. |
| [Screens](screens) | Money, note formatting and Chat rendering cases. |
| [Time](time/README.md) | Recurrence rules, local time and occurrence exceptions. |
| [Query plans](query-plan-allowlist.json) | Reviewed exceptions to query-plan checks. |
