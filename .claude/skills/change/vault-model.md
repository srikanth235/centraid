# Changing the vault model

The vault is one SQLite file on the phone. The Rust core is its only writer. Every app is a projection of it, and every write is a typed command that goes through one commit guard. A model change touches many layers that must agree, and most of the agreement is held by tests that fail until you update the matching generated file. Use [stack/sqlite](../stack/sqlite/centraid.md) for SQL, DDL and transaction craft; this skill is about the repo's shape and what bites.

## What a change touches, in order

1. **The model**: [crates/vault/src/model.rs](../../../crates/vault/src/model.rs) (behaviour for the generated `Kind` and `Rel`, including `Kind::host()`, `Kind::CONCEPTS` and `Kind::CONTAINERS`) and [crates/vault/src/lookups.rs](../../../crates/vault/src/lookups.rs) (`LOOKUP_TABLES`, the fixed vocabularies) and [crates/ontology](../../../crates/ontology) (the `Vault` type, DDL helpers, the text tokenizer `text::index_words`).
2. **The baseline DDL**: [contracts/migrations/001_baseline.sql](../../../contracts/migrations/001_baseline.sql), a hand-written file that founds a new vault and seeds its rows. It is reached with `include_str!` by [crates/vault/src/migrations.rs](../../../crates/vault/src/migrations.rs).
3. **The format identity**: [crates/vault/src/format.rs](../../../crates/vault/src/format.rs) `SCHEMA_DIGEST`, a BLAKE3 over `sqlite_schema`. Open and restore refuse a file whose digest differs.
4. **Generated contracts**: [contracts/schema/vault-ddl.sql](../../../contracts/schema/vault-ddl.sql) (`export-ladder-ddl`), [contracts/schema/vault-commands.txt](../../../contracts/schema/vault-commands.txt) (`export-commands`).
5. **Commands**: [`crates/vault/src/commands/`](../../../crates/vault/src/commands), registered in [crates/vault/src/commands/mod.rs](../../../crates/vault/src/commands/mod.rs). A command runs inside `Vault::execute`, which runs the commit guard in [crates/vault/src/log/guard.rs](../../../crates/vault/src/log/guard.rs).
6. **Search**: [crates/vault/src/index.rs](../../../crates/vault/src/index.rs) (the commit's side of the index: `search_owed`, `DEPENDENTS`; `index/text.rs` `text_of`), which writes the attached index file (`<stem>.index.db`, its own ladder `contracts/migrations/index/001_index.sql`: search, `alert`, `geo`), [crates/search](../../../crates/search) (reading, matching).
7. **The app plane**: `crates/domain`: the kind's `KINDS` row, its reads and its actions ([app-plane](app-plane.md)).
8. **Backup**: the snapshot census in [crates/vault/src/backup/snapshot.rs](../../../crates/vault/src/backup/snapshot.rs). It is derived from the file, so it rarely needs editing, but a restore compares it table by table.

## The steps, in order

1. **Decide the table's place in the model first.** A new thing with a title and a trash is a new _kind_: a seed row in `entity_kind` (with its `linkable`, `may_be_top`, `may_be_named` and `may_be_unnamed` attributes), its `home_shape` rows, a generated `Kind` variant, a host table (its own, `activity` or `grouping`), and nothing else. A new relation between entities takes `edge_shape` rows saying which kinds it may join. Each distinct relation generates a `Rel` variant. A thing that is none of these is a _child row_ of one kind and cascades from it. A star or an archive is a column of `entity` (`starred_at`, `archived_at`), never an edge. A thing's one home is `entity.parent_id`, never a column of its own table. Why: the model has one supertype and one cascade; a parallel mechanism is a second truth.
2. **Edit the pre-v0 baseline in place.** [`001_baseline.sql`](../../../contracts/migrations/001_baseline.sql) is the only vault schema. Do not add a migration, dual reader or conversion for an unreleased format. Refuse an incompatible file without rewriting it. The [migration module](../../../crates/vault/src/migrations.rs) defines the release boundary.
3. **Write the DDL to the doctrine** ([invariants](reference/vault-rules.md)): generated `kind` column and composite `(id, kind)` foreign key for a kind row, an explicit `ON DELETE` on every foreign key, every FK's first child column leading an index (a partial index `WHERE col IS NOT NULL` when mostly NULL), `STRICT` where the neighbours are. **A list that can grow is a lookup table with a foreign key, never a CHECK list or a Rust match**: a list of bare codes is a domain of the one `vocab(domain, code)` table, and a column that takes one carries a generated `<col>_domain` constant and `FOREIGN KEY (<col>, <col>_domain) REFERENCES vocab(code, domain)`; a vocabulary with more columns keeps its own table. To add a value, edit the SQL seed and rerun `cargo xtask lists` to generate its Rust mirror. Handle the new variant in exhaustive matches. No CHECK or trigger names a value a lookup table holds (`commitments.rs` reads every CHECK and trigger to prove it). A CHECK keeps only a closed state machine or a shape that cannot grow.
4. **Run the digest test and paste the value.** `cargo test -p centraid-vault the_schema_digest_is_the_founded_files` fails printing `found: <hex>`; put it in `SCHEMA_DIGEST`. Run the test after every baseline change. Use the computed digest from the founded schema.
5. **Regenerate the contracts.** Run `cargo xtask lists --check`. Run `cargo run -p centraid-vault --bin export-ladder-ddl > contracts/schema/vault-ddl.sql` and, when commands change, `cargo run -p centraid-vault --bin export-commands > contracts/schema/vault-commands.txt`. Never hand-edit them. A foreign key that deletes nothing and has no purge rule, a blob column that is not a history slot and a renter, and a foreign key with no index are each red in [crates/vault/tests/suite/commitments.rs](../../../crates/vault/tests/suite/commitments.rs), `purge_rules.rs`, `history.rs` and `blob_release.rs` until classified. A rule the schema holds gets a raw-SQL row in `tests/suite/schema_rules.rs`.
6. **Write the commands.** One typed command per verb, named `<kind>.<verb>`, in the owning app's file. A per-kind verb that duplicates a shared verb (`entity.*`, `tag.*`, `flag.*`, `edge.*`, `container.*`, `blob.*`, `derivative.*`) is not written. A write to an entity's row, its kind row (host) or its child rows stamps `updated_at` and queues the re-index by itself: commit-time TEMP triggers record the entity and `Vault::commit` drains them ([pitfalls](reference/vault-review.md)). A command calls `ctx.touch(id)` only for what the triggers do not see (see [pitfalls](reference/vault-review.md)). A create uses `insert_entity` and `born`. Refuse with a sentence, not a SQL error.
7. **Make search see it.** Text a member searches goes in `text_of`; an edge re-indexes the end whose text reads it automatically (`contains`, `about`, `with`: the `to` end; `tagged`: the `from` end; `related`: both), and never stamps `updated_at`; a link whose text lives on an end the triggers skip calls `mark_for_index` on it; a title that labels other things (a tag, list, project, calendar, account) belongs in `DEPENDENTS`. A command never writes the index file: the commit writes `search_owed` in its own transaction and the index file is written right after. The incremental-index-equals-rebuild commitment (`index_owed.rs`, `index_past.rs`, `index_geo.rs`: `assert_equals_a_rebuild`) must stay green for your command.
8. **Teach the plane.** Register the read (shape, keyset, bounded) and the action (inverse, confirm class, chat surface) in `crates/domain` ([app-plane](app-plane.md)); the registry test fails until each is. Add a year-3 scale test if the read is hot ([pitfalls](reference/vault-review.md)).
9. **Update the shell contracts if the wire changes** (`room.proto` fields, never a command name in a shell). Read [crates/core-ffi/CONTRACT.md](../../../crates/core-ffi/CONTRACT.md) before touching an ABI or wire field; removed wire fields are `reserved` by number and name, never reused.

[Data invariants](reference/vault-rules.md) · [Read bounds and following](reference/vault-reads.md) · [Declaration and review pitfalls](reference/vault-review.md) · [SQL craft](../stack/sqlite/centraid.md)

## Year-3 scale tests

The shared `crates/domain/tests/suite/read_registry.rs` year-3 test exercises representative hot registered reads for every domain app module against one deterministic 27,600-row corpus. `Year3Shape` names each row count; the fixture walks complete keyset pages, checks each page bound and uniqueness, exercises bounded child reads, and proves the starred note remains visible outside the ordinary first window. This is count/page coverage, not a latency benchmark or a claim that every registered read runs against this corpus. When a change adds a hot read or grows a table that scales with years of use (notes, transactions, photos, events), extend the shape and its assertion in the same change. Timings are reported as provenance, never as ceilings.

## How to check it

```sh
cargo test -p centraid-vault the_schema_digest_is_the_founded_files   # prints the new SCHEMA_DIGEST
cargo run -p centraid-vault --bin export-ladder-ddl > contracts/schema/vault-ddl.sql
cargo run -p centraid-vault --bin export-commands > contracts/schema/vault-commands.txt
cargo test -p centraid-vault            # commitments, lookups, schema_rules, ladder_ddl, command_list, format_identity, restore_drill, backup_snapshot
cargo test -p centraid-domain --test suite read_registry::  # registered read plans, shapes and year-3 walks
cargo test -p centraid-domain --lib                  # domain helpers and derived calculations
cargo xtask gate --profile pr           # the real gate; one crate green is not enough
```

`export-ddl` in [crates/ontology](../../../crates/ontology) prints a vault file's schema; point it at a copy, never a live file. The `mobile-jvm` profile runs on Linux with the repository's Cargo tooling plus JDK 21; it does not need the Android SDK. CI runs it on Ubuntu. Android and iOS device or native framework builds have separate platform requirements. The nightly profile includes the restore drill; if you cannot run the full gate, name which profile steps you ran.

## Final checklist

- [ ] Place in the model decided (kind, relation or child row); the [release policy](../stack/sqlite/centraid.md) checked before choosing the baseline or a new rung.
- [ ] `SCHEMA_DIGEST` updated; `vault-ddl.sql`, and `vault-commands.txt` regenerated, not hand-edited.
- [ ] Every FK has an explicit delete rule and an index on its first child column; any no-action pointer has a purge rule.
- [ ] Commands upsert (no REPLACE), call `ctx.touch` only where the commit triggers do not reach, refuse with sentences, collect blobs and return `released` where they can drop one.
- [ ] Search text in `text_of`; `DEPENDENTS` covers labelling rows; `mark_for_index` only for a link the edge triggers skip; incremental index equals rebuild.
- [ ] Sealed cells never indexed, logged or copied.
- [ ] The kind's `KINDS` row, its reads and its actions are registered in `crates/domain`; no SQL outside the confined crates.
- [ ] Year-3 test extended for any hot or growing read; query-plan test green without a new ledger row; every new index has a reader.
- [ ] No list kept twice: a generated file regenerated with `cargo xtask lists`, never hand-edited.
- [ ] CHECK, delete-rule and timestamp sweeps done.
- [ ] Gate profile run (or the part that cannot run on Linux named).
