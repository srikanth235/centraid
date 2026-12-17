# The phone's backup

The phone is the sole writer. v0 pairs one vault with one blind gateway. The format and owner rulings are in [`contracts/backup/spec.md`](../../../contracts/backup/spec.md); member promises are in [product.md](product.md), wire and gateway invariants in [gateway.md](gateway.md), and presentation in [screens.md](screens.md).

The Rust plane is [`crates/vault/src/backup/`](../../../crates/vault/src/backup/mod.rs), over the synchronous `Store` trait. [`crates/core/src/phone/`](../../../crates/core/src/phone/mod.rs) owns the gateway connection and short vault lock acquisitions. Native shells enumerate metadata and provide streams; they do not decide transfer policy.

## Formats and keys

All objects use `centraid-sealed/5` (`CSB5`), with no pre-v0 reader. `BackupKeys::from_root` requires both the root key and the actual 32-byte Ed25519 vault id. Every AEAD AAD binds that id, the object kind, and the keyed name. Names are derived from plaintext hashes under `K_name`; the gateway cannot derive a name from a public hash.

- `RecordsNode` is a SQLite range or tree node. Its name binds the plaintext hash and `EncodingProfile`. Records use pinned zstd level 3 only when shorter. `RecordsRef` is 69 bytes: name, ciphertext digest, ciphertext length, and profile.
- `BlobChunk` is at most 4 MiB and always raw. Its name is `chunk_name(keys, chunk_hash)`. A blob of at most 4 MiB needs no stored chunk list: its database hash is its chunk hash, including the empty blob.
- A larger blob has one raw, sealed `BlobManifest` at `manifest_name(keys, blob_hash)`. Its `CBM1` body binds the whole hash, total size, and ordered chunk hashes. Opening it checks the expected whole hash and size; each fetched chunk is independently authenticated and hashed.

Padmé padding, canonical flags, vault-bound AAD, deterministic SIV nonce, and zero padding are checked strictly on open. [`sealed5-vectors.json`](../../../contracts/crypto/sealed5-vectors.json) pins the format. Semantic classes such as previews and originals belong to policy, never to the blob naming scheme.

## The physical snapshot

`Root v7` contains the write counter, schema version and digest, SQLite page size and count, capture time, rolling database accumulator, `range_root`, `blob_set_root`, and bounded authenticated ancestry. It contains no upload progress, media type, timestamps belonging to blobs, exclusion flags, chunk refs, or gateway directory.

The range tree has a branch of at most 1024 leaves; each leaf names at most 1024 64 KiB ranges. These two levels cover 64 GiB. A warm edit loads only the changed leaf; unchanged leaves are reused by reference. Pass-scoped temporary SQL queues expand one new and prior metadata node at a time, skip equal Merkle names, page `Exists` calls and retain at most 32 send references. The aggregate `records_diff` helper remains for small golden comparisons.

The `BlobSet` is a radix tree over the unique `blob(hash, size)` rows. Each entry is exactly 40 bytes. Every node carries checked `blob_count` and `total_bytes`. A leaf holds at most 256 entries; larger sets split by the next hash byte. Deletion collapses any subtree with at most 256 entries to the same leaf a complete rebuild produces. This canonical rule avoids history-dependent shapes; a merge-only-at-64 rule would contradict byte-for-byte equality with a rebuild. Incremental updates and full construction are tested against each other.

For range `i`, `range_tag(i, bytes)` hashes `"centraid-db-range-v1"`, its big-endian index, and the bytes. `db_accumulator` is the wrapping sum of four little-endian u64 lanes. Incremental capture subtracts old tags and adds new tags, including growth and truncation. Every restore recomputes it; an incremental checkpoint has the same verification strength as a full one.

`take_streaming_with_vault_slot` opens a read-only `PinnedPages` transaction using `sqlite_dbpage` under a short vault slot, freezes the blob delta, and releases the slot before transfer. It streams each dirty range directly to `Exists` and `Bundle` while keeping the SQLite read pin. No range ciphertext or library file is written to a disk spool.

The pin is a stable committed image while writes continue. If WAL growth during capture exceeds 32 MiB, the pass drops the pin, durably folds changed ranges, and returns `SnapshotRestart`. The driver re-pins and skips already-held objects. This is a clean retry, without `Restage` or a staging-size cliff.

Full capture runs only when there is no prior checkpoint, the saved disk mark is missing or differs, page size differs, or an explicit check requests it. The disk mark covers main-file identity, length, nanosecond times, and the first 4096 bytes, including SQLite's change counter. Merely opening a fresh `Vault` handle does not invalidate it. Full capture checks the actual schema and SQLite integrity on the pin. Warm captures read no clean ranges and do not scan the vault's blob or renter tables when the ledger's write counter matches.

WAL tracking stores both salts and the last consumed committed frame. `frames_after` seeks past consumed frames, seeds the checksum from the previous committed frame header, verifies the header and every new frame checksum in the WAL's declared byte order, and advances only through a valid commit marker. Committed and pending range bitmaps each use at most 128 KiB; a bounded touched-word list merges committed transactions without retaining per-frame page numbers. Rolled-back, torn, or stale preallocated tails cannot move the cursor. The ordinary write path checks WAL file size before folding, without recounting its committed prefix. Ordinary completion uses `wal_checkpoint(PASSIVE)`. At 16 MiB it also attempts `TRUNCATE`; an active reader may refuse truncation without invalidating the saved incremental state. Before an offline fold truncates anything, all outstanding ranges are durable in `dirty_range`. A normal close also folds the known WAL changes made by `PRAGMA optimize`, checkpoints passively, and records the resulting disk mark and WAL position together. A mismatched mark or invalid checksum stays untrusted and forces verification; a close never legitimizes an external main-file change.

## The rebuildable `CBS3` ledger

`<stem>.state.db` has application id `CBS3` and one `001_founding.sql` rung. It is separate from `vault.db`; the vault baseline and `SCHEMA_DIGEST` are unchanged. Its contents can be rebuilt. It stores no credential or plaintext file bytes.

- `sync_meta` tracks applied vault writes, newest checkpoint and writes, accumulator, disk mark, WAL position, and video policy.
- `gateway` is a singleton. It stores the identity, endpoints, writer epoch, acknowledged root and write counter, discovery and claim state, health notes, and checkpoint-bound check results.
- `blob_owner` records every renter and derivative owner, including slot, type, whether standalone video or sealed, and priority time. `blob_state` holds transfer eligibility, tier, source, retries, and `gateway_confirmed` independently for each hash.
- Partial indexes select ready work by tier and capture time, and retries by due time. Status aggregates are maintained in the same ledger transaction; a status visit does not walk a 90,000-item library.
- `discovery_candidate` persists native metadata before a platform cursor advances. It records no byte acknowledgement. A separate derivative request renders an already-read original. A failure backs off that candidate and leaves other imports eligible. Disconnect cancels pending candidates and readers for that origin. Opening the saved foreground vault resumes enrolled stores without asking for permission again.
- `blob_manifest_cache` stores known large-file chunk hashes. `partial_ingest` is a bounded cache of restart metadata, confirmed chunks, boundary hashes, and a serialized BLAKE3 frontier. `native_pause` evicts paused native hash rosters from RAM into a version-bound cache of at most 64 sources.
- `range_state` retains refs and tags. `snapshot_range` holds speculative refs and tags while a capture streams. It contains no range bytes. `snapshot_dirty` freezes dirty stamps in SQL; capture streams its indices into the bounded range bitmap, and success clears only still-matching stamps. Removed range tags are streamed during truncation. Snapshot blob tables freeze the hash/size delta and its baseline; prefix queries load at most one leaf at a time. The new root, range metadata, accumulator, WAL position, and acknowledged delta are promoted together in one transaction.
- The node cache, `dirty_range`, `pinned_checkpoint`, and retention state are also device-local bookkeeping.

Hash rosters are loaded only after reserving their memory. Manifest, partial-ingest and paused-native metadata use transactional SQLite incremental BLOB writes in windows of at most 64 KiB, avoiding whole serialized roster copies. Main and temporary SQLite caches are capped at 512 KiB for these writes.

`Vault::commit` collects `CommitBackupDelta` while the mutation set is available. Immediately after the vault commit, beside the index update, it applies that delta to `state.db` and advances `applied_vault_writes`. A gap after a power cut is detected by comparing the counters. `reconcile_from_vault` then streams the blob/renter rows and repairs the ledger. Equal counters cost zero blob or renter scan queries.

A caller may lose the ledger and re-pair, without losing the gateway's backup. Confirmations are rebuilt from authenticated heads, `Exists`, and bundle acknowledgements. A missing or refused answer never sets `gateway_confirmed`.

For work after capture see [transfer](transfer.md), [credentials and restore](recovery.md) and [proof](recovery.md#proof).
