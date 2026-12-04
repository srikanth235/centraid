# `crates/vault` — the authority's file

Everything durable a Centraid phone knows about a vault is in one SQLite file, and everything that writes to it goes through `Vault::commit` ([#1020](https://github.com/srikanth235/centraid/issues/1020)). The phone is the vault's only writer ([#1029](https://github.com/srikanth235/centraid/issues/1029)); this crate is the file, its doors and its commands, and the backup plane that copies it to the member's gateways ([#1080](https://github.com/srikanth235/centraid/issues/1080)). It sits on `crates/ontology`'s reading of the model.

```sh
cargo test -p centraid-vault
cargo run -p centraid-vault --bin export-ladder-ddl > contracts/schema/vault-ddl.sql
cargo run -p centraid-vault --bin export-commands > contracts/schema/vault-commands.txt
cargo run -p centraid-vault --bin export-ontology-page   # the published page's schema section
```

## The map

| Module | What it owns |
| --- | --- |
| `file` | `Vault::create` / `open`, the one writable connection, `read` under `query_only`, the pragma set, `finish`. |
| `migrations`, `format` | The ladder (one rung, `001_baseline.sql`, hand-written); the file's `application_id` and schema digest. |
| `log` | The commit guard — `BEGIN IMMEDIATE`, the body, `COMMIT`, with an `update_hook` reporting which tables a commit touched — and SQL identifier quoting. |
| `value`, `canonical`, `clock`, `time`, `error` | A SQLite value and its JSON; the one canonical JSON spelling; time and ids as injected facts; civil time and recurrence; `VaultError`, with `DiskFull` typed. |
| `commands`, `action_key`, `model`, `index` | `Principal`, `CommandDefinition`, `Registry`, the gate order and the shared verbs (`entity`, `tag`, `flag`, `edge`, `container`, `blob`, `person`, `follow`), which serve a Locker item as they serve every kind, and Locker's own (`locker.*`: what involves a secret or Locker's structure); the key an executed `act` leaves so a retried one is not applied twice, and the write counter on the `vault` row; `Kind`, `Rel`, `Flag` and `fold_label`; the re-index at commit into the one `search` table. |
| `history` | **Every record's earlier values** (#1185): temp triggers record an entity's state before a commit changes it, `settle` keeps it as one `revision` row only when the state differs, and `earlier_versions` / `history.restore_version` / `history.undo` read and restore it. `TABLES`, `OMITTED`, `BLOB_SLOTS` and `CONTENT` are the one classification; `tests/history.rs` fails on a table, kind, blob column or `OMITTED` column it does not cover. See the module's docs for how a Locker item's sealed cells are kept (as ciphertext, masked on read). |
| `bootstrap` | `Vault::found`: the vault row and its owner. |
| `ontology_doc` | The published ontology page's schema section, rendered from a founded vault (`export-ontology-page`), and the sentence each table has on it; `tests/ontology_page.rs` holds the page to it. |
| `page`, `testdoor` | Wire keyset-paged reads (`keyset_page_reading_only`), kind counts (`count_kind`) enforcing the sealed-column wall, and the questions a test asks of a copy. |
| `bytes`, `blob`, `originals` | The byte door (`BlobStore`, `Located`, and `FsBlobStore` over a plain directory); claiming bytes (`blob`, `derivative`), where they are, and garbage collection from `PRAGMA foreign_key_list`; the originals this device holds and the albums whose originals stay. |
| `custody` | The one sealed-value format (the Locker `lk1:` cell) and the phone's Locker doors (a sealed item cell, a sealed field's value, a custom one-time-code field's seed); no key material — see [`src/custody/README.md`](src/custody/README.md). A custom field of kind `sealed` or `otp` holds its value only in `value_sealed` (`otp` keeps its kind so a page shows a rolling code): the schema forbids `value_text` for both and requires a sealed value for `otp`. A file founded before those CHECKs has another schema digest and is refused whole at open, never read, indexed or backed up. |
| `stage` | Named stages of founding and of a migration rung, with a per-thread hook a fault test uses to stop or fail a real run there (a child killed at a stage, a full disk). Absent in production. |
| `backup` | **The backup library** (#1243): physical records checkpoints (`centraid-sealed/5`), independently confirmed blobs, a rebuildable device ledger, bounded streaming to one gateway, retention, and restore. See below. |

## The backup library (`backup`)

The contract is `contracts/backup/spec.md`.

| Module | What it owns |
| --- | --- |
| `naming` | The backup keys from the vault's root key, and the vault's claims on content (`content_hashes`, `claims_after`). |
| `files` | The complete blob and renter inventory for reconciliation and restore, including revisions, derivatives, shared assets, and paired motion. |
| `content` | At most 4 MiB chunks sealed in place under a shared 13 MiB Rust memory budget, leaving room for native frames within the phone's 16 MiB limit; durable BLAKE3 frontiers support verified resume. |
| `tree` | Root v7: SQLite metadata, a rolling range accumulator, two-level RangeTree, canonical BlobSet of unique `(hash, size)` pairs, and bounded ancestry. Media upload progress never changes the root. |
| `wal` | Checksummed committed frames after the saved salt and cursor; torn and rolled-back tails cannot advance it. |
| `snapshot` | A pinned SQLite read streams dirty 64 KiB ranges directly to the gateway. Matching disk marks preserve incremental work across reopen; missing or mismatched marks trigger full verification. WAL growth can request a clean re-pin. |
| `state` | `<stem>.state.db` (`CBS3`, one founding rung): singleton gateway, acknowledgement and check results, blob owners and ready queues, metadata discovery candidates, partial ingest and manifest cache, range tags, node cache, dirty ranges, and resumable GC. Vault commits capture deltas; only a write-counter mismatch reconciles the full inventory. |
| `store` | The `Store` trait one gateway answers (bundle, exists, head, set_head, a delete naming its head, list, snapshots, held, undo, check, fetch and ranged get), and `MemoryStore` over the gateway's own rules. |
| `engine` | Priority records publication and independent blob transfer, eligibility over every owner, bounded bundles and preemption, indexed status, read-back, and head-bound resumable collection. |
| `retention` | Head, 7 daily, 4 weekly, 6 monthly, and pinned divergent checkpoints. An unreadable kept tree stops collection. |
| `restore` | Records first with accumulator, schema, integrity and entity checks before installation; previews and originals follow. A verified local baseline is adopted without a second gateway walk. |
| `drill` | `dump`, every row of every table, for proving a restored vault is the one that was lost. The drill itself is `tests/restore_drill.rs`. |

There is **no backup index in the vault**. The separate ledger is rebuildable, and upload confirmations never enter the records tree. Names are keyed functions of plaintext hashes. The plane speaks through `Store`; the phone's core wires it to `crates/gateway`'s client.

## Decisions specific to this file format

Each with its reason in the module, and each recorded as a decision.

- **`application_id = CEN2`, a schema digest and a `user_version` counting this ladder's own migrations** (D-1020-D1-2). `format.rs` holds `SCHEMA_DIGEST`, and open and restore refuse a file of the model before #1135 (`CEN1`) or with other tables, with a sentence.
- **The commit pair is the only writable connection** (D-1020-D1-5). `Vault::read` sets `PRAGMA query_only`, so a write through a read is refused by SQLite rather than by a reviewer.
- **The pragmas are stated, not inherited**: `journal_mode = WAL`, `synchronous = FULL`, `secure_delete = ON` (a purge also merges the search indexes so the words leave their pages), `journal_size_limit`, `fullfsync` and `checkpoint_fullfsync` on Apple targets, a 4 KiB page and no auto-vacuum. Auto-checkpointing is disabled; the core checkpoints after recording the dirty ranges, including on a normal close.
- **`VaultError::DiskFull` is a typed answer** (D-1020-D1-8), classified on SQLite's primary code and on `ErrorKind::StorageFull`, so a handler's own `?` carries it.
- **One history, kept at the commit door** (#1185): a commit that changes an entity's title, kind row or child rows keeps the state it had BEFORE as one `revision` row (canonical JSON; a note's words and a document's bytes in their own cells so a blob is a real foreign key). A creation, an unchanged commit and trash/restore write none; a purge takes it with the record. A version stores no diff: `earlier_versions` derives what changed by comparing consecutive states. Each edit costs the size of the entity's captured state (about 600 bytes for a person with two contact points), once per commit and not per field.
- **The derived `<stem>.index.db` keeps the full-text indexes** `search` and `search_past`, contentless and keyed by entity/version ids. The commit guard writes them from the entities a command touched (`index.rs`); `crates/search` only reads them.
- **The baseline migration and its `contracts/` fixture are ONE file** (D-1020-D1-13): `contracts/migrations/001_baseline.sql`, with `contracts/schema/vault-ddl.sql` rendered from it by `export-ladder-ddl` and held equal by `tests/ladder_ddl.rs`. The model was rebuilt whole in [#1135](https://github.com/srikanth235/centraid/issues/1135).

## The interface its consumers use

| Consumer | What it uses |
| --- | --- |
| `crates/core` | `Vault` and its commands and doors; `backup::{snapshot, engine, state, store, restore, retention, files, naming}` for the phone's passes. |
| `crates/core` (`api.rs`) | `Vault::page_raw`, `page::and_row_filters`, `page::apply_field_mask`, and `commands::Registry` remain low-level vault mechanisms. App-plane screen reads use the typed Rust read registry in `crates/domain`. |
| `crates/blobs` | `bytes::BlobStore`, which `ContentBytes` implements, and the device state's `local_bytes`. |
| `crates/centraid` | `backup::restore::restore_check` for `doctor`, and `backup::drill::dump` for the restore drill. |

`crates/api-proto` is deliberately **not** a dependency: everything here is plain Rust and the conversion to wire messages happens at the edge.

## The tests that hold it

`tests/restore_drill.rs` backs up with the real engine, loses everything and restores in the order of R3; `tests/backup_tree.rs` holds the counts content addressing promises; `tests/backup_snapshot.rs` the dirty ranges, the full read, the checkpoint and a snapshot taken while another thread commits; `tests/backup_state.rs` the device state's constraints, incremental ledger and indexed queue plans; `tests/backup_engine.rs` the engine against `MemoryStore`; `tests/backup_sim.rs` the seeded simulation with its faults, its invariants and its planted bugs (`CENTRAID_SIM_SEEDS` for more seeds); `crates/centraid/tests/restore_drill.rs` runs the product's drill against the real gateway; `src/migrations.rs`'s tests prove the climb itself (order, contiguity, and a rung that fails mid-way rolling back whole); `tests/history.rs` edits a record of each kind twice, reads the versions and their diffs, restores, undoes and purges, and proves a creation and an unchanged commit write no history, and that a changed password is kept only as ciphertext, masked on read and restored with the item, and `tests/locker_plaintext_gate.rs` plants a one-time-code field's seed, opens every sealed part of a snapshot and finds no Locker plaintext, and holds every entity-wide reader (the entity and edge pages, the search index, `text_of`, the action keys, revisions, whose states hold plain fields and sealed ciphertext, never a plaintext) to carrying no cell and no Locker row; `tests/founding_kill.rs` (a child killed at each stage of founding, no timing), `tests/disk_full.rs` (the log insert, founding and a migration at open on a full disk) and `tests/clock_bound.rs` are the failure matrix's vault half. A migration at open makes no copy of the vault: it runs on the opened connection and the file is the only one.

`#![forbid(unsafe_code)]`; there is no `unsafe` in this crate and no reason for there ever to be.
