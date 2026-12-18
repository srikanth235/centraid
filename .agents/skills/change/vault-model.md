# Changing the vault

## One current baseline

Centraid is pre-v0. Edit the [founding schema](../../../contracts/migrations/001_baseline.sql) directly. Keep its [digest](../../../crates/vault/src/format.rs) and generated [contracts](../../../contracts/schema/) in sync using the [exporters](../../../crates/vault/src/bin/). Check new fields against the [schema commitments](../../../crates/vault/tests/suite/commitments.rs). No migrations, parallel readers, dormant fields or speculative compatibility for unreleased formats.

Open and restore must refuse an incompatible schema clearly and leave the file intact (#1214). A destructive reset is never a schema solution.

## Decide what has its own lifetime

A record with its own identity, history and trash needs a kind. A fact owned by a record or a connection between records rarely does. A content hash names bytes. Two records can share those bytes while keeping independent histories.

- Use the same [command path](../../../crates/vault/src/commands/) from screens, imports, followers and Chat. Protect invariants at the database or commit boundary. An invalid operation must leave no partial history, index entry or orphaned attachment.
- Preserve all live uses of bytes, including retained revisions. Never put sealed fields into a derived projection.
- Trace what can outlive its owner, including pending results, previews, temporary files, search and widgets. On trash, purge, revoked access or vault replacement, distinguish what must disappear from what history or another live record must retain. Check Undo and restore.
- Keep cleanup incremental. Page renumbering defeats incremental backup. Preserve the [storage constraints](../stack/sqlite/centraid.md) and confirm the [backup census](../../../crates/vault/src/backup/snapshot.rs) covers the changed data.

Use [kind coverage](../../../crates/domain/tests/suite/kind_action_registry.rs) and [behaviour tests](../../../crates/domain/tests/suite/kind_behaviour.rs) to check the full lifetime. Follow a real record across reopen and recovery where persistence changes.
