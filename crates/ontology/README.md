# `centraid-ontology`

The schema authority's narrow end: **open a vault file and render its shape** ([#1020](https://github.com/srikanth235/centraid/issues/1020), [#1135](https://github.com/srikanth235/centraid/issues/1135)). The model itself — kinds, relations, seeds — is `crates/vault`'s baseline (`contracts/migrations/001_baseline.sql`); this crate keeps no copy of it, no registry and no corpus.

| Module | What it holds |
| --- | --- |
| `vault` | `Vault::open` — foreign keys on, journal mode read — and the `sqlite_master` walk (`schema_objects_of`). |
| `ddl` + `bin/export-ddl` | The renderer behind `contracts/schema/vault-ddl.sql` (written by `centraid-vault`'s `export-ladder-ddl`, diffed by `crates/vault/tests/suite/ladder_ddl.rs`), and a command that prints any vault copy's schema. |
| `jsvalue` | A SQLite value's JSON spelling, which is JavaScript's own (`Number.prototype.toString`): the row image `crates/vault` hands its callers. |
| `scratch` | A directory name for a vault a test will throw away, and the repository root. |

## What it does not do

- **No migrations and no version window.** The ladder, `application_id` and the downgrade refusal are `crates/vault`'s.
- **No app graph mirror.** Relations are read by their owning vault/domain APIs: `edge`, `link`, `event_guest`, and kind-specific foreign keys retain their own stored shape.
- **No writes, no commands.** Commitments whose mechanism is the command gate are held by `crates/vault/tests/suite/commitments.rs`.

```sh
cargo test -p centraid-ontology
cargo run -p centraid-ontology --bin export-ddl -- <a copy of vault.db>
```

`#![forbid(unsafe_code)]`; there is no `unsafe` in this crate and there is no reason for there ever to be.
