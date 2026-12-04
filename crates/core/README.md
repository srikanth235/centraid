# `centraid-core`

The message loop: one handle, four entry points, one role ([#1020](https://github.com/srikanth235/centraid/issues/1020), [#1029](https://github.com/srikanth235/centraid/issues/1029)).

Everything a shell can ask for goes through `call` and everything the core volunteers comes back through `next_event`. There is no third surface, and that is the point: a shell that could reach the vault directly would be a second gateway.

## The four entry points

| Function | Contract |
| --- | --- |
| `Core::open(config)` | opens the file, runs migrations, **returns**. Nothing dials: a gateway is reached only by a pass a shell asks for. |
| `handle.call(request)` | synchronous from the caller's view. **Never from a UI thread** — a debug assertion fires when the shell named one. |
| `handle.next_event(timeout)` | blocks on a **bounded** queue (`EVENT_QUEUE_CAP = 1024`). `Ok(None)` is a timeout, not an error. |
| `handle.close()` | unblocks every waiter with `CoreError::Closed`, then releases. Idempotent. Calls afterwards are typed errors. |

**A vault closed over the ABI opens again in the same process.** The byte store is a directory of files with no lock and no index ([#1080](https://github.com/srikanth235/centraid/issues/1080)), so nothing a closed core held can stand in the next open's way; `crates/core-ffi/tests/reopen.rs` holds that at the C boundary.

Plus `handle.cancel(request_id)`: cancels an in-flight **unbounded** operation. A bounded read is refused rather than cancelled, and the refusal is typed — bounded reads hold a SQLite read transaction, and cancelling one leaves it to be rolled back by a dropped future.

## The event queue

Bounded, and **nothing is dropped**. When it fills, sync stalls and a `HealthEvent { stalled: true }` says so. A dropped change event would be a screen that stays wrong until something else happens to touch the same row, which may be never — slow is a state a member can be told about; wrong is not.

Change events **coalesce** per `(table, pk)` set while they wait, and the coalesced event carries the **highest** commit seq it covers, because an overlay clears against a commit seq. Coalescing is lossless: a change event never carried values, only the keys a screen re-reads.

A stall that happens with the queue full of change events is **reported late**, on the first slot a drain frees, rather than by dropping a change event to make room. Without that the shell would learn a stall ended without ever learning it began.

## One role

`Role` is deleted ([#1029](https://github.com/srikanth235/centraid/issues/1029) §1): the phone is the only host that opens a vault, so the `Gateway`, `Seat { Replicated }` and `Seat { Thin }` roles collapsed into one and the enum went with them — see the module docs in `lib.rs`.

## The `VaultApi` verbs

`api.rs` implements the typed page, invoke, describe and parked operations, plus `content_urls` for store and library locations. There is no `reveal` verb: Locker reveals run through the vault's Locker commands after `locker.mark_used` stamps the item as used.

## App queries

`Request::AppQuery` runs a registered query in the core and answers a typed message. The request and the answer are oneofs in `app_query.proto`, one arm per query at the **same number in both**. Its shell-specific arms are `chat_threads`, `chat_thread` and `chat_card` at 70–72 (`app_query/chat.rs`), with `shell_backup_status` and `holdings` answers. Every per-app range left with the old app plane and its numbers are not reused. App-plane SQL reads are declared in `crates/domain` and run by its Rust read registry; they are not separate `app_query.proto` arms.

`app_query.rs` holds the dispatch for shell chat queries and time-zone resolution (`zone_of`). A denial is an arm of the answer; a vault failure is answered as itself and never as a denial; a read that reaches its own stated ceiling is `CoreError::ReadBoundReached` (`ERROR_CODE_READ_BOUND_REACHED`).

## The backup plane (`phone`)

One phone vault pairs with one blind gateway over `iroh` QUIC. `centraid_vault::backup` owns CSB5, Root v7, the CBS3 ledger, snapshots, restore, and the dual-plane `SyncEngine`. The core supplies native byte streams, device credentials, and request scheduling. See [the backup contract](../../contracts/backup/spec.md).

| Module | What it does |
| --- | --- |
| `phone/mod.rs` | Derives vault-bound backup keys, opens the device ledger, reads holdings, and offers only complete, checked photo units for freeing space. |
| `phone/pair.rs` | Pairs from a QR payload or `XXXX-XXXX` short code, durably hands off the writer credential, and publishes encrypted CD2 slot 0. |
| `phone/drive.rs` | Flushes Records independently of Blobs, runs one gateway's engine under the transfer policy, retries a fresh pin after WAL growth, and yields native chunk boundaries to pending previews and vault assets. `records_only` requests publish pending records without draining media. |
| `phone/link.rs` | Authenticates one gateway, signs head/delete/undo requests, and sends shared memory-backed bundle frames without copying their payload. |
| `phone/check.rs` | Restores into a scratch file, checks the database and required content names, and reads back sampled chunks and whole originals. |
| `phone/status.rs` | Reads incremental ledger totals and acknowledgement write counters. Status does no full vault or content-tree walk. Individual delete warnings use indexed blob receipts. |
| `phone/phrase.rs` | Validates and presents the recovery phrase. |
| `phone/backup_reads.rs`, `phone/shell_reads.rs` | Serve Backup and Home's status through the shell's read door. |
| `phone/fetch.rs` | Fetches a small file directly by its keyed plaintext-hash name, or a large file through its authenticated manifest. Interrupted verified chunks survive a restart. |
| `phone/restore.rs` | Restores records from recovery words and CD2 slot 0 or a pairing code, checks lineage, claims the writer epoch, rebuilds derived indexes, and leaves media to bounded subsequent passes. |
| `stage.rs` | Hashes native resources in one pass, seals and uploads bounded chunks directly, checkpoints verified BLAKE3 frontiers, and accepts a seek only after checking version, size, prefix, and boundary proofs. Owned files and derivatives go into ByteStore. |
| `follow/mod.rs` | Persists metadata-only camera-roll pages before advancing their native cursor. A separate ingest step commits an item after its required paired resources and preview are present. |

No backup ciphertext is spooled to disk. The phone-wide transfer pipeline reserves at most 16 MiB, including native buffers. A signed higher writer epoch stops writes; checkpoint lineage and pinned divergent roots remain protected during takeover and retention.

## One mutex over the vault (D-1020-D2-9)

`Vault` keeps its commit-guard depth in a `Cell` and is therefore `!Sync`. Real concurrent reads need a pool of read connections, which needs `PRAGMA` statements, which is SQL — and `sql-confinement` confines SQL to five crates this is not one of. So every call is serialised through one mutex, and the reader pool is an owner hand-off to `crates/vault`. See `handle.rs`'s module docs for the three options and what option 3 costs.

`cargo test -p centraid-core`.
