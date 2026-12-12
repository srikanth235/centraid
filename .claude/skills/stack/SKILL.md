---
name: stack
description: SQLite REPLACE loses delete-hook accounting; JSON map ordering changes under feature unification; macOS assesses newly written executables.
---

# Non-obvious implementation traps

- SQLite `REPLACE` deletes the displaced row without the delete-hook accounting the commit census needs. Use an upsert; see [commit guard](../../../crates/vault/src/log/guard.rs) and [commitments](../../../crates/vault/tests/suite/commitments.rs).
- Cargo unifies `serde_json` features: object print order may change when another crate enables `preserve_order`. Compare JSON values directly; canonicalize keys when serialized order matters. [Properties](../../../crates/vault/tests/suite/properties.rs) exercises canonical ordering.
- macOS assesses a newly written executable before first execution. Prefer an existing system binary for fake tools; wait for a complete observable output or child exit rather than asserting elapsed time. [Bonjour tests](../../../crates/gateway/src/server/bonjour.rs) exercise the child boundary.

[Structural enforcement](../../../crates/xtask/src/rules.rs) and [DDL enforcement](../../../crates/xtask/src/ddl_rules.rs) own source boundaries. [Mobile setup](../../../mobile/README.md) owns platform-toolchain traps.
