# SQLite

Use the linked SQLite documentation for engine behavior, including SQL embedded in Rust. Confirm plans and features with the bundled engine. Check the [current baseline](../../../../contracts/migrations/001_baseline.sql), the [opener](../../../../crates/vault/src/file.rs) and the caller together.

| Change | Practice | Centraid constraint |
| --- | --- | --- |
| Tables, keys or constraints | [Schema design](general/schema-design.md) | Enforce invariants in SQLite and test invalid direct writes. Keep IDs binary, audit instants in signed epoch milliseconds and day-only values as civil dates. Use the injected clock. |
| Queries, indexes or pagination | [Query performance](general/query-performance.md) | Bind values. Inspect `EXPLAIN QUERY PLAN` on representative data. A covering scan can still visit every row. Bound work with indexed predicates, a stable keyset and a unique tie-breaker. Test ties, missing values and the full traversal. |
| Writes, backup or recovery | [Concurrency and durability](general/concurrency-durability.md) | Keep one writer and short atomic transactions. Update in place to preserve identity and dependents. Use the [snapshot path](../../../../crates/vault/src/backup/) so committed WAL changes survive. |
| Failures or slow reads | [Diagnostics](general/diagnostics.md) | Reproduce on a disposable copy. Check rows, statements and VM steps. Keep elapsed time out of test assertions. |

## Choosing a query optimization

Simplify the query first and use existing indexes. Add a targeted index when the measured benefit justifies its storage and write cost. Keep [business totals derived from the source records](../../product/principles.md). For indexing that requires auxiliary tables or triggers, show why simpler options leave a [real bottleneck](../conventions.md#when-extra-complexity-is-justified) and verify consistency through edits, deletion and restore.

Measure cache hits and misses separately. Use timings to assess impact and work counts to catch regressions in tests.

## Vault changes

Follow [vault policy](../../change/vault-model.md) for schema edits. Pre-v0 changes go into the single baseline. Preserve format refusals, secure deletion and bounded cleanup. Never vacuum the vault or renumber its pages. Close every handle before replacing a file.

Adapted from [SQLite Operations](https://github.com/0xDarkMatter/claude-mods/blob/25a03abe26f6c595243a81104e831ab8c597bdbf/skills/sqlite-ops/SKILL.md) ([MIT](../licenses/claude-mods-LICENSE)) and [Bama](https://github.com/daveebbelaar/bama/blob/22dc792ea040a35270c219c669f626594267aa1f/skills/code/performance/SKILL.md) ([MIT](../licenses/Bama-LICENSE)).
