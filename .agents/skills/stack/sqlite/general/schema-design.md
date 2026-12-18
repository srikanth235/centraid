# Schema and integrity

Start with the [current baseline](../../../../../contracts/migrations/001_baseline.sql) and [vault model](../../../change/vault-model.md). Trace a proposed field through writes, reads, history, deletion and recovery. Keep one source of truth for each fact. Decide whether a relationship owns its child before choosing a delete action.

- Use [STRICT tables](https://www.sqlite.org/stricttables.html) and constraints to enforce the storage contract. SQLite can still coerce compatible values. Test stored types and boundary values through direct writes.
- A `CHECK` that evaluates to NULL passes. A `UNIQUE` index generally allows multiple NULLs. Use `NOT NULL` when absence is invalid and test the intended behavior for optional and composite keys.
- Reference primary or compatible unique parent keys. Match key order and collation. Index child keys when parent updates or deletes would scan growing tables. Verify [foreign key enforcement](https://www.sqlite.org/foreignkeys.html) on the actual connection. Changing it inside a transaction has no effect.
- Test delete, Undo and purge with shared dependents. Check every writer of constrained values. Keep sealed values out of derived indexes.

For a pre-v0 change, edit the baseline and refresh its digest and generated contracts together. Test founding and reopening, invalid writes and refusal of incompatible files without mutation. Follow the [change checks](../../../change/SKILL.md) for exporters and platform coverage.
