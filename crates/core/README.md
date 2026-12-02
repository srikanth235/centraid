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

The phone is the vault's only writer and backs it up to the gateways its member paired, over `iroh 1.5.0` QUIC (`ALPN = centraid-backup/1`) ([#1080](https://github.com/srikanth235/centraid/issues/1080), [#1212](https://github.com/srikanth235/centraid/issues/1212)). The doors are arms of `call`, documented clause by clause in [`crates/core-ffi/CONTRACT.md`](../core-ffi/CONTRACT.md) §4c–4g; the plane underneath is `centraid_vault::backup` and the client is `centraid_gateway`'s.

| Module | What it does |
| --- | --- |
| `phone/mod.rs` | The `Keyring` (vault keys and backup keys, from the seed at an index), the `Plane` (the device state `<stem>.state.db`, the staging area `<stem>.staging/` opened once per core under `CoreConfig::staging_ceiling`, the scratch copies), `backup_status`, `held_whole`, `releasable`/`released`. |
| `phone/pair.rs` | `pair_phone` from a gateway's `PairPayload` v3 QR or 8-character Crockford Base32 short code (`XXXX-XXXX`): first contact authenticating the gateway's 32-byte Ed25519 `EndpointId` directly, a claim (or a takeover by claim when the gateway already holds the vault), publishing the updated `CD1` discovery record, and the safety number both ends print. |
| `phone/drive.rs` | The `drain` door, a thin I/O driver over `centraid_vault::backup::engine`: snapshot when due (the vault's clock; never while unchanged; at once when asked, owed or the directory is dirty; every range restaged and a full read when a gateway has no `conf`), `link::reach_all`, then the engine's passes stepped in a local loop (records of every gateway before thumbnails of any before originals of any, round robin) under the member's rule per class (`Conditions`: Wi-Fi only by default, photos on cellular optionally, video originals never metered, "Back up now" sends records on metered, `exclude_videos`, and path-aware `Relayed` policy holding heavy originals over public relays while confirming records and thumbnails), the deadline checked between steps, one retry after `Restage`, then read-back, retention collect (at most every 6 hours, never metered), `housekeeping` and `fetch::bring_originals`. It names library-only originals in `need_bytes`; both mobile shells run passes in-process over iroh QUIC (no `os_bundles` handoff). |
| `phone/link.rs` | The plane's `Store` over the async iroh QUIC client, and reaching every paired gateway at once under one cap (`reach_all`, a typed `Reach` each: `ok`, `unreachable`, `untrusted`, `too_old`, `pair_again`, `moved`, `frozen`, `busy`; a dead gateway costs the cap, not a turn). Reports `ConnectionPath::Relayed` for path-aware bandwidth policy, and watches cancellation while a call waits (`set_cancellation` gives the client its stop). |
| `phone/check.rs` | "Check my backup": restores each reachable gateway's records into `<stem>.scratch/`, opens the vault through the ladder, asks `exists` over every media chunk, samples whole files and withdraws the claim (`DeviceState::withdraw`) at a gateway where something is missing or damaged. |
| `phone/status.rs` | `backup_status` per class (records, thumbnails, originals: `ClassStatus` on `Destination.classes` and `BackupStatusResponse.classes`) and the wait reasons (including `WaitReason::Relayed`); `apps` rows are no longer filled. |
| `phone/phrase.rs` | The 24 words as the member sees and enters them: validation and the words' normal form. |
| `phone/backup_reads.rs`, `phone/shell_reads.rs` | The core's reads for the Backup screen and for the shells (status, the line and what the shell needs without a vault open). |
| `phone/fetch.rs` | One original by content hash (`fetch_original` walks refs from the newest tree, verified against the hash) and `bring_originals`, R3's third restore phase (a restore leaves `<stem>.originals-owed`). |
| `phone/restore.rs` | From the 24 words alone (resolving the encrypted Pkarr `CD1` discovery record) or with an optional `PairPayload` v3 / short code: read every listed gateway's head via `Directory` v2, take the greatest `(epoch, generation, writes)` (`unproven_newest` and `confirm_unproven` when the newest cannot be proved), claim at every gateway that answered (E5), restore records, then thumbnails inside the call, and leave originals to the passes after. A claim that landed is never forgotten: if keeping the vault fails twice the answer names it `claimed` and the checked file stays, so restoring again finishes it. |
| `stage.rs` | The stage door v2: owned bytes into the content store, library items hashed as they stream and, for chunks a gateway is owed and only as far as the staging budget allows, sealed into staging in the same stream (every chunk ref recorded in `blob_chunk`, so the next snapshot lists the original; nothing is sealed at import), derivatives staged `for_hash` with their `tier`. |

Every call to a gateway is bounded: QUIC connect and handshake, then an idle limit on streams, and a Cancel is seen while a transfer waits (`centraid_gateway::client`).

A gateway that answers `MOVED` with a claim the vault key signed, above the epoch this phone holds there, stops that gateway's pass; when every paired gateway has superseded this phone the pass is refused `ERROR_CODE_VAULT_MOVED`, and `backup_status.frozen` says so. `tests/phone_backup.rs` drives the doors against the real gateway harness, and `crates/centraid/tests/restore_drill.rs` is the drill.

## One mutex over the vault (D-1020-D2-9)

`Vault` keeps its commit-guard depth in a `Cell` and is therefore `!Sync`. Real concurrent reads need a pool of read connections, which needs `PRAGMA` statements, which is SQL — and `sql-confinement` confines SQL to five crates this is not one of. So every call is serialised through one mutex, and the reader pool is an owner hand-off to `crates/vault`. See `handle.rs`'s module docs for the three options and what option 3 costs.

`cargo test -p centraid-core`.
