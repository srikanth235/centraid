# SQLite in Centraid

## Repository constraints

Apply these before general SQLite advice:

- **Vault ownership:** `vault.db` lives on the phone, and the Rust core is its only writer. Writes go through `Vault::commit` in [`crates/vault/src/log/guard.rs`](../../../../crates/vault/src/log/guard.rs); reads go through `Vault::read` in [`file.rs`](../../../../crates/vault/src/file.rs). SQL belongs in the vault, ontology, search, or domain crates. The gateway's `state.db` is separate bookkeeping.
- **Current vault schema policy:** [`contracts/migrations/001_baseline.sql`](../../../../contracts/migrations/001_baseline.sql) is the only rung and is edited directly until the first release; from the first release on it is frozen and a schema change appends a new rung, because compatibility between releases is a requirement. [`contracts/schema/vault-ddl.sql`](../../../../contracts/schema/vault-ddl.sql) is generated. Follow [change/vault-model](../../change/vault-model.md) for model changes.
- **Fixed file behavior:** the opener sets WAL, `synchronous = FULL`, a busy timeout, foreign keys on, and `auto_vacuum = NONE`. `VACUUM` does not run on the live vault because backups preserve page ranges. Live vault copies use SQLite's online backup API on the vault connection.
- **Write discipline:** use short `BEGIN IMMEDIATE` transactions and `INSERT ... ON CONFLICT ... DO UPDATE`; never `OR REPLACE`. Keep list reads bounded and paginate by key rather than `OFFSET`.
- **Identity and types:** vault ids are UUIDv7 text and timestamps are ISO-8601 text; gateway timestamps are integer milliseconds. An instant column is checked to the clock's one form (`YYYY-MM-DDTHH:MM:SS.mmmZ`, `strftime('%Y-%m-%dT%H:%M:%fZ', c) IS c`); an event's `starts`/`ends` are checked under its `timing`; a command canonicalises an instant it is handed before it writes it.
- **No host clock in DDL.** A column default or a trigger never reads `'now'`: the command stamps the injected clock. No touch triggers, no `row_version` guards. `cargo xtask rules` (`no-host-clock-in-ddl`) fails on `'now'`, `CURRENT_*`, `unixepoch()` or `julianday()` in a ladder; `strftime(<format>, <column>)` is the shape check, not a clock read.
- **Every index has a reader.** A registered app read or a vault statement uses it, or it is the child-side index of a foreign key. `crates/domain/tests/suite/read_registry.rs::every_index_has_a_reader` checks app reads; `crates/vault/tests/suite/index_walks.rs` checks vault statements. An index with neither reader nor foreign-key role is removed, not listed.
- **A rule a command enforces is also in the database** (a CHECK, a trigger, a composite foreign key), and the command still refuses first, with its sentence. A test writes the bad row with raw SQL.
- **Flags are columns, not JSON.** A value a SQL statement filters or joins on (a wikilink's title, a cursor, a stated title) is a column. JSON is for what only Rust reads.
- **One `position` type: REAL**, in every table that orders rows (edges, containers, contact points, tasks, rules): a position between two others is their midpoint, which an integer cannot hold. A new ordered table uses it too.
- **WITHOUT ROWID for small rows only** (a key and a few small columns: `alert`, `budget`, `edge_shape`, `action_key`). A table of rows that carry text or JSON (`revision`, `derivative`) is an ordinary rowid table; a table whose rows must be numbered in the order they were made (`blob.seq`) says `AUTOINCREMENT`, which never reuses a number.
- **Seekable cursors only.** A page or a sync cursor is a keyset on an indexed key (`blob.seq`, `(sort, id)`), never `OFFSET`; the plan test sees it seek.
- **No key-value state tables.** A setting or a counter is a column of the row it describes (`vault.writes`), not a row of a table of names and values.
- **Every database has an id and a version ladder.** A vault says `application_id` and `user_version`; so does the gateway's `state.db`.
- **The pragma set** is also `secure_delete = ON` (a purge erases the file's copy; FTS5 `secure-delete` removes each row's postings, and idle `index::merge` bounds segment maintenance to sixteen pages per table), and on Apple targets `fullfsync` and `checkpoint_fullfsync` = ON. Founding is atomic (a `.founding` side file, flushed, renamed); `open` validates application id, schema version and schema identity, and runs `PRAGMA quick_check` unless an existing validated `CBS3` ledger has the same saved main-file disk mark. A matching mark preserves incremental work across background wakes; missing or mismatched state still runs the full check and answers `Damaged` on failure. Explicit backup checks and restores always run the full integrity check; a migration runs on the connection that was opened, so foreign keys, the injected clock and the injected ids survive it. No plaintext copy of the vault is made beside it.

## Checks for the change

Start with the repository checks that match the change:

- Schema or model change: run `cargo test -p centraid-vault`; regenerate the artifacts with the commands in [change/vault-model](../../change/vault-model.md).
- Gateway schema or SQL change: run `cargo test -p centraid-gateway`.
- Read path or index change: inspect the query plan and run the relevant app/core query-plan check; use the `pr` gate when the schema, index, or query behavior changes.
- For any change, run the matching `cargo xtask gate --profile <local|pr|nightly|release|mobile-jvm>`. The `mobile-jvm` profile runs in Linux CI with Cargo and JDK 21; no Android SDK is required. When documentation-site scripts change, run `bun install --frozen-lockfile && bun run docs:build && bun run docs:smoke`.

Profile queries only when the change targets performance or measurements show a regression. Seed data at realistic volume, inspect `EXPLAIN QUERY PLAN`, and compare before and after. See [`diagnostics.md`](general/diagnostics.md) for the performance loop, repo tools, and error table; see [`query-performance.md`](general/query-performance.md) for deeper plan interpretation and index design.

## General SQLite references

These references cover engine-level techniques; apply the repository constraints above where they differ:

- [`schema-design.md`](general/schema-design.md): types, constraints, keys, and normalization.
- [`query-performance.md`](general/query-performance.md): indexes, plans, pagination, and measurement.
- [`concurrency-durability.md`](general/concurrency-durability.md): WAL, locking, busy handling, and durability.
- [`migration-patterns.md`](general/migration-patterns.md): generic deployed-database versioning and table rebuilds.

For a deployed database that must preserve existing files, the general rule is to leave an applied migration immutable, add a forward migration, and test it against representative old data. Centraid's vault follows it from the first release on; before then the single baseline is edited in place, as [change/vault-model](../../change/vault-model.md) describes.

The error table and guidance are adapted from [Bama](https://github.com/daveebbelaar/bama) by Dave Ebbelaar (MIT, [license](licenses/Bama-LICENSE)). The SQLite references are from [claude-mods](https://github.com/0xDarkMatter/claude-mods) by 0xDarkMatter (MIT, [license](licenses/claude-mods-LICENSE)).
