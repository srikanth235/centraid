# SQLite in Centraid

## Repository constraints

Apply these before general SQLite advice:

- **Vault ownership:** `vault.db` lives on the phone, and the Rust core is its only writer. Writes go through `Vault::commit` in [`crates/vault/src/log/guard.rs`](../../../../crates/vault/src/log/guard.rs); reads go through `Vault::read` in [`file.rs`](../../../../crates/vault/src/file.rs). SQL belongs in the vault, ontology, search, or domain crates. The gateway's `state.db` is separate bookkeeping.
- **Schema changes.** Follow the [pre-v0 baseline policy](../../change/vault-model.md). Edit [the baseline](../../../../contracts/migrations/001_baseline.sql) and regenerate [the DDL](../../../../contracts/schema/vault-ddl.sql).
- **Fixed file behavior:** the opener sets WAL, `synchronous = FULL`, a busy timeout, foreign keys on, and `auto_vacuum = NONE`. `VACUUM` does not run on the live vault because backups preserve page ranges. Use the [pinned snapshot](../../backup/phone.md) for backup. Copying only the main file of a live WAL database can lose commits.
- **Write discipline:** use short `BEGIN IMMEDIATE` transactions and `INSERT ... ON CONFLICT ... DO UPDATE`; never `OR REPLACE`. Keep list reads bounded and paginate by key rather than `OFFSET`.
- **Identity and types.** [The DDL](../../../../contracts/migrations/001_baseline.sql) stores entity IDs as 16-byte blobs. See [vault invariants](../../change/reference/vault-rules.md) for UUID generation. Store audit instants as non-negative integer epoch milliseconds. Keep civil dates and event `starts` and `ends` in the checked text representation for their timing (zoned UTC, floating or date). Canonicalise incoming instants before writing. Gateway timestamps use integer milliseconds.
- **No host clock in DDL.** A column default or a trigger never reads `'now'`: the command stamps the injected clock. The [commit guard](../../../../crates/vault/src/log/guard.rs) maintains `entity.edit_version` for stale edits. Keep change tracking in the commit path. `cargo xtask rules` (`no-host-clock-in-ddl`) fails on `'now'`, `CURRENT_*`, `unixepoch()` or `julianday()` in a ladder; `strftime(<format>, <column>)` is the shape check, not a clock read.
- **Every index has a reader.** A registered app read or a vault statement uses it, or it is the child-side index of a foreign key. `crates/domain/tests/suite/read_registry.rs::every_index_has_a_reader` checks app reads; `crates/vault/tests/suite/index_walks.rs` checks vault statements. An index with neither reader nor foreign-key role is removed, not listed.
- **A rule a command enforces is also in the database** (a CHECK, a trigger, a composite foreign key), and the command still refuses first, with its sentence. A test writes the bad row with raw SQL.
- **Flags are columns, not JSON.** A value a SQL statement filters or joins on (a wikilink's title, a cursor, a stated title) is a column. JSON is for what only Rust reads.
- **One `position` type: REAL**, in every table that orders rows (edges, containers, contact points, tasks, rules): a position between two others is their midpoint, which an integer cannot hold. A new ordered table uses it too.
- **WITHOUT ROWID for small rows only.** Examples include `blob`, `edge_shape` and `action_key`. Large data such as `revision` uses a rowid table. Use `AUTOINCREMENT` when numbers must never be reused, as for `entity.n` in the search indexes.
- **Seekable cursors only.** A page or a sync cursor is a keyset on an indexed key (`(sort, id)`), never `OFFSET`; the plan test sees it seek.
- **No key-value state tables.** A setting or a counter is a column of the row it describes (`vault.writes`), not a row of a table of names and values.
- **Every database has an id and a version ladder.** A vault says `application_id` and `user_version`; so does the gateway's `state.db`.
- **The pragma set** is also `secure_delete = ON` (a purge erases the file's copy; FTS5 `secure-delete` removes each row's postings, and idle `index::merge` bounds segment maintenance to sixteen pages per table), and on Apple targets `fullfsync` and `checkpoint_fullfsync` = ON. Founding is atomic (a `.founding` side file, flushed, renamed); `open` validates application id, schema version and schema identity, and runs `PRAGMA quick_check` unless an existing validated `CBS3` ledger has the same saved main-file disk mark. A matching mark preserves incremental work across background wakes; missing or mismatched state still runs the full check and answers `Damaged` on failure. Explicit backup checks and restores always run the full integrity check; a migration runs on the connection that was opened, so foreign keys, the injected clock and the injected ids survive it. No plaintext copy of the vault is made beside it.

## Checks for the change

Start with the repository checks that match the change:

- Schema or model change: run `cargo test -p centraid-vault`; regenerate the artifacts with the commands in [change/vault-model](../../change/vault-model.md).
- Gateway schema or SQL change: run `cargo test -p centraid-gateway`.
- Read path or index change: inspect the query plan and run the relevant app/core query-plan check; use the `pr` gate when the schema, index, or query behavior changes.
- Run the matching [profile](../../land/gate.md). See [platform limits](../../land/mobile-commands.md).

Profile queries only when the change targets performance or measurements show a regression. Seed data at realistic volume, inspect `EXPLAIN QUERY PLAN`, and compare before and after. See [`diagnostics.md`](general/diagnostics.md) for the performance loop, repo tools, and error table; see [`query-performance.md`](general/query-performance.md) for deeper plan interpretation and index design.

## General SQLite references

These references cover engine-level techniques; apply the repository constraints above where they differ:

- [`schema-design.md`](general/schema-design.md): types, constraints, keys, and normalization.
- [`query-performance.md`](general/query-performance.md): indexes, plans, pagination, and measurement.
- [`concurrency-durability.md`](general/concurrency-durability.md): WAL, locking, busy handling, and durability.
