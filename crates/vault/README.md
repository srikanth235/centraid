# `centraid-vault`

The phone’s [Rust core](../core/README.md) uses this crate to create, read and change the member’s SQLite vault. The vault holds the authoritative records. The [content store](../blobs/README.md) holds app-owned bytes, and the [search index](src/index.rs) can be rebuilt from the records.

## Opening and changing a vault

[File handling](src/file.rs) and [format checks](src/format.rs) protect both open and restore. The application ID identifies the file format. A schema digest detects unexpected table definitions. Preserve refusal paths for incompatible and damaged files.

Centraid is pre-v0. Edit the [current baseline](../../contracts/migrations/001_baseline.sql) in place and follow the [contract checks](../../contracts/README.md) for the digest, generated DDL and command registry. The [index schema](../../contracts/migrations/index/001_index.sql) is separate.

Use `Vault::read` for queries. SQLite enforces read-only access during the closure. For a change, follow the [typed commands](src/commands) through the [commit guard](src/log/guard.rs). It starts the write transaction and rolls back unfinished work. Check [history](src/history), search visibility and deletion behavior when changing a record’s lifecycle. [Locker](src/custody/README.md) also protects secret values and file contents.

## Backup and recovery

The [backup engine](src/backup/engine.rs) works with [snapshots](src/backup/snapshot.rs), [content](src/backup/content.rs) and [device state](src/backup/state.rs). Upload progress lives separately from the member’s records. The [phone](../core/src/phone) controls transfers. The [gateway](../gateway/README.md) stores objects sealed by [`centraid-media`](../media/README.md).

An upload acknowledgment alone cannot establish that a backup will open. Follow [restore](src/backup/restore.rs) and the [recovery drill](src/backup/drill.rs) to see what is checked before reporting success. The [backup specification](../../contracts/backup/spec.md) describes what the member can rely on.

## Verification

From the repository root, run `cargo test --locked -p centraid-vault`. Start with these focused suites when reviewing a change.

```sh
cargo test --locked -p centraid-vault --test suite -- format_identity:: commitments:: secure_delete::
cargo test --locked -p centraid-vault --test suite -- backup_engine:: restore_drill::
```
