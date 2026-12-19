# `centraid-ontology`

This crate inspects SQLite schemas and supplies shared value and text rules. The [vault](../vault/README.md) owns the [database baseline](../../contracts/migrations/001_baseline.sql), format checks and commands.

- [`vault`](src/vault.rs) opens a file and enumerates its schema objects. [`ddl`](src/ddl.rs) renders them as SQL.
- [`jsvalue`](src/jsvalue.rs) handles JSON values and JavaScript number formatting. [`money`](src/money.rs) defines currency minor units.
- [`text`](src/text.rs) keeps folding and tokenization consistent between the search index and queries.

To inspect a local database, run these commands from the repository root with a **copy** of the file.

```sh
cargo test --locked -p centraid-ontology
cargo run --locked -p centraid-ontology --bin export-ddl -- /path/to/copy/vault.db
```

To refresh the committed DDL from the baseline, follow the [contract instructions](../../contracts/README.md).
