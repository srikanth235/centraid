# Review a schema change

## What an app declares

An app is a first-party module of `crates/domain`, not a principal: it holds no credential. It declares, as Rust `const`s and checked by tests: its `KINDS` rows, its registered `READS` (the tables each may read, held by SQLite's authorizer; sealed Locker columns denied to every module) and its `ACTIONS` (each wrapping one vault command, with its inverse, confirm class and chat surface). There is no `manifest.json` and no free SQL: [app-plane](../app-plane.md) states each declaration and the tests that hold it. Every invocation carries an `invoke_key`. A refusal is a sentence, not an error.

## Pitfalls

- **Editing `001_baseline.sql` and forgetting the digest.** Two tests go red at once (`format_identity`, `ladder_ddl`); fix the digest first, then regenerate.
- **A foreign key with no index on its child column.** Deleting a parent then scans the child once per deleted row. A purge or an emptied trash turns quadratic. The commitment test catches it; the query-plan test catches the read-side twin.
- **A new read that scans or sorts a big table.** The read registry's plan gate ([`crates/domain/tests/suite/read_registry.rs`](../../../../crates/domain/tests/suite/read_registry.rs)) plans every registered read over the founded schema, and fails a scan or a sort the shape forbids. The fix is an index in the baseline, not a row in [contracts/query-plan-allowlist.json](../../../../contracts/query-plan-allowlist.json).
- **A write the commit triggers do not see.** `history::install` puts TEMP triggers on the connection that record touched entities in `temp.centraid_commit_touched`; `Vault::commit` drains it, stamps `updated_at` (with the instant the command's first `touch` or `insert_entity` used, else the commit's) and queues the re-index. Covered: an `entity` change to `title`, `deleted_at` or `purge_at`; an update to any column of a host table or a child table that really changed (`OLD IS NOT NEW`, so an upsert that writes the same values does nothing), except those in `NEVER_TOUCHES` (`history/shape.rs`: today `locker_item.last_used_at`, a use is not an edit; this list is separate from the history's `OMITTED`, so an immutable or bank-stated column a command moves still touches); an insert or delete of a child row or host row. Edges only re-index, never stamp, and only the end whose text reads the relation: `contains`, `about`, `with` the `to` end, `tagged` the `from` end, `related` both (and a `related` label change). Not covered, so the command still calls `ctx.touch(id)` / `ctx.mark_for_index(id)`: a note's `about` edge (the one `edge_shape` row that is `anchored`) touches the note at its start (`edge.rs`), and no other edge touches; a purge re-indexes what a purged note was `about` and what the purged entity labelled (`entity.rs`); cross-entity writes the triggers have no table for (`measurement`, `message`, `derivative`, `origin`); a `link` and a `mention` are outside a snapshot and are written by their own commands.
- **A command that works on the wrong kind.** Notes and Photos both hold containers; every command states its kind and refuses the other's id with a sentence, and every reader filters on kind.
- **Adding a CHECK value without its writers.** Sweep mechanically (below); a CHECK value nothing writes is dormant schema.
- **Never weaken a test, budget, ledger or allowlist to go green.** (Wall-clock budgets were removed, owner ruling 2026-11-04; what remains are counts and sizes.) Fix the code.

### The mechanical sweeps (part of the review, not extras)

Reading alone found none of the reproduced purge and merge bugs. For any model change run these with grep or a throwaway query against a founded vault:

1. **Every CHECK value against its writers**: each value of each CHECK list has at least one command that writes it and a reader that filters on it, and Rust enums equal the SQL list.
2. **Every FK's delete rule against its siblings**: list `PRAGMA foreign_key_list` for the tables around yours; a sibling with a different rule needs a reason. New pointers into `entity` that delete nothing need a purge rule.
3. **Every table's timestamps**: each mutable table has `created_at` / `updated_at` as its neighbours do, and the command sets them (an entity's `updated_at` is stamped by the commit triggers, or by `touch` where they do not reach). A child row's changes stamp its parent.
4. **A citation is not a justification.** If a rule or comment cites a past ruling, re-judge it on its merits for the product now; surface what survives only because someone ruled it.

[Return to verification](../vault-model.md#how-to-check-it)
