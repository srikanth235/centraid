# Transactions, durability and recovery

Follow the [vault opener](../../../../../crates/vault/src/file.rs) for connection settings. The durable vault uses WAL, full synchronization, secure deletion and platform-specific flushes. Derived stores have different recovery requirements. Keep their settings separate.

## Writes

- Keep one owner for a logical [transaction](https://www.sqlite.org/lang_transaction.html). Pass it to helpers. Commit related changes together and test rollback after a partial failure. Finish statements promptly. Keep network calls, expensive computation and suspension outside the transaction.
- Preserve the single writer. An immediate transaction can acquire the write lock early when the owner intends to write. Inspect contention and stale read snapshots before retrying. Only retry a whole operation when replay is safe.
- Prefer targeted updates. [REPLACE](https://www.sqlite.org/lang_conflict.html) can delete an existing row and trigger cascades. Use an explicit conflict target and update only the intended fields when an upsert is part of the contract. Verify dependents and history survive.

## Snapshots

Readers in [WAL mode](https://www.sqlite.org/wal.html) retain a snapshot. Long reads can block checkpoint progress. Release cursors and transactions promptly and keep cleanup incremental.

Committed data may still be in the WAL. Use the [vault snapshot implementation](../../../../../crates/vault/src/backup/snapshot.rs) for backup. Never copy only a live main file, discard sidecars or run `VACUUM` on the vault. Page identity matters to incremental backup. Close all handles before replacement. Test restore with committed WAL data and verify an interrupted or rejected operation leaves a usable original.
