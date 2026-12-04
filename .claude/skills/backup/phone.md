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

## Owners and policy

Every foreign key into `blob(hash)` must have an owner: documents, note attachments, photo stills and motion, avatars, message attachment thumbs, Locker fields, revisions, and derivative outputs. Schema walks and raw-row tests enforce coverage. Shared hashes fold policy across all owners. If `ByteStore` holds a hash, that source takes precedence over a stale OS locator.

A Live Photo is a paired photo unit. Its `motion` owner inherits its parent's capture or creation time and follows photo cellular policy. `exclude_videos` never excludes it. Completion and Free up space require both still and motion hashes confirmed. Include videos excludes only standalone Photos originals. Video Note/Document assets and revisions remain included. Any unsealed video owner blocks metered transfer of shared bytes. Live Photo motion has no standalone-video classification.

Locker `value_blob` and revision `field:*` bytes remain sealed under the Locker key. They are opaque, never video, never a derivative, never excluded by video policy, and never eligible for Free up space. A shared hash cannot remove the sealed owner’s inclusion requirement. A separate unsealed video owner still prevents metered transfer. Backup sealing adds its outer envelope without opening the Locker envelope; the plaintext gate scans both stored objects and opened backup envelopes for planted secrets.

Trash retains renter references until committed purge, including overdue trash the member may still restore. A revision's `revision_blob` keeps the earlier bytes while its entity lives. A derivative's `out` is an ordinary rented blob; OCR or caption text remains in SQLite records.

## Dual-plane execution

Plane A publishes records. Plane B uploads blobs and never rewrites `Root` or calls `SetHead`. The conductor coalesces edits for 1.5 seconds, caps continuous-write staleness at 10 seconds, and flushes immediately for Back up now and backgrounding. Records have their own QUIC request stream and priority memory reservations; a large media upload yields at a chunk/bundle boundary.

Records capture groups small range and tree objects into 384 KiB bundles under one 768 KiB memory reservation, so a small edit publishes its complete records graph in one bundle. Physical tree nodes are capped at 128 KiB plaintext. One phone-wide budget bounds the Rust pipeline to 13 MiB, leaving room for native frames within the 16 MiB phone-wide limit. Producers seal 4 MiB chunks and overlap one bundle with transfer. Bundles contain at most 32 small objects or two large chunks, with an 8 MiB payload boundary. A chunk-hash roster larger than 128 KiB limits a large bundle to one chunk and applies backpressure at each chunk checkpoint, keeping native metadata and ledger serialization within the budget. Records waiters take precedence over new producer reservations.

Work order is previews, then Notes/Documents/Locker/avatars, then camera-roll originals. Small vault assets can preempt a large file at a boundary. Library scheduling gives newest-first work a 64 MiB quantum and oldest-first work a 16 MiB quantum, so recent photographs and older large videos both progress. Eligibility is recomputed from the member's rule, metering, and selected direct or relay path between bundles.

For known chunk hashes, `Exists` precedes file reads and seeking skips held chunks. Every read is checked against its expected hash. A first-time sequential PhotoKit restart replays and hashes from offset zero, skips sealing and upload for held chunks, and sends only the missing suffix. Seekable sources must validate version, declared size, first 64 KiB, boundary 64 KiB, and frontier before restoring a saved offset; mismatch falls back to replay. A file is confirmed only after its whole hash and size pass and its manifest is held when required.

## Native discovery

PhotoKit and MediaStore Stage 1 pages contain metadata only, at most 500 items. There is no file-byte cap on discovery, and no discovery hash pass. Candidate persistence precedes the PhotoKit persistent token or MediaStore cursor acknowledgement. Stage 2 asks for the selected file's bytes on demand and streams through the same Rust pipeline.

Native cursors retain their source identity, staging id and sequence across bounded quanta, independently of scheduler lane. Priority lane 0 and library lanes 1 and 2 share the same pool of at most three readers. Before admission, at most three idempotent stage probes reclaim readers whose Rust sessions were cancelled by source deletion, scheduler discard or restore; reclamation closes the provider without reading its suffix or reopening it.

iOS replays a boundary date if the cursor asset disappeared or moved; an unreadable paired motion resource leaves the Live Photo pending. Android generation and deletion handling preserve cursor progress. Limited access, a failed read, and absence from a completed page never imply deletion. `gone_at` changes only on a positive platform deletion signal under full access, or the member's own delete/keep action. Before iOS frees an asset, the resource set must exactly match the unchanged backed-up still/motion references; extra, edited, or unreadable resources refuse release.

Both shells execute passes in-process. iOS uses its foreground departure task and scheduled processing windows; Android uses WorkManager. There is no OS upload handoff. Every native stream carries its owning vault id.

## Single-gateway discovery and credentials

The encrypted `CD2` discovery record uses deterministic slot 0 from `K_backup`. Recovery also accepts a QR payload or `XXXX-XXXX` short code. Discovery supplies an address; it does not replace signature, gateway identity, writer epoch, or lineage checks. No secondary claims, multi-slot fan-out, sealed gateway directory, peer repair, or round-robin gateway scheduler exists in v0.

Before spending a pairing secret or claiming the vault, the shell persists and reads back its pending random bearer in its device secret store. Retries reuse that bearer. Tokens remain outside SQLite and the core's disk files: iOS uses `AfterFirstUnlockThisDeviceOnly` without iCloud synchronization; Android uses a non-exportable Keystore key and preferences excluded from OS backup. Keys use both vault and gateway ids.

A fresh phone still cannot prove the gateway has not rolled back to an older authenticated checkpoint. It returns `unproven_newest` with the date and label, fetches no database ranges, and claims nothing until `confirm_unproven` is explicit. An authenticated competing checkpoint is compared by `compare_lineage`; divergent heads are pinned before any takeover. `vault_id`, `gateway_id`, `writer_epoch`, and `pinned_checkpoint` remain meaningful despite the singleton. A successful claim revokes the old writer, whose next write is refused as moved.

## Restore, check, and collection

`Restore::open` requires one gateway and fetches only Root and the range branch. Records recovery loads one range leaf at a time, streams each batch of at most 64 ranges through a one-object callback into `<target>.restore-partial`, and persists the verified metadata in the staged CBS3 cache. It retains no complete range-reference vector. The durable sibling checkpoint uses a bitmap of at most 128 KiB for the largest 64 GiB range tree; resume validates completed ranges against their expected references before skipping downloads. The BlobSet is lazy, so missing media metadata cannot block records recovery. Adoption uses the staged disk-backed metadata cache without another gateway request.

Every restore verifies database dimensions, the rolling accumulator, SQLite `quick_check`, application id, schema version and digest, the vault write counter, and bidirectional entity/host-row semantics. A newer schema or mismatched model is refused. Only a fully checked file is renamed over the target; failure leaves an existing target intact. Before adopting the verified file, a bounded local reread initializes range tags, references and the accumulator, reconciles blob owners, and rebuilds canonical BlobSet nodes from SQLite without another gateway request. Its complete baseline is promoted atomically; the actual disk mark is recorded after installation, so a restored phone also wakes incrementally. The index file and sidecars are derived, discarded and rebuilt from restored rows. The drill compares records, search, spatial results, and alerts.

Writer credentials are persisted before any database range is fetched. When newest cannot be proven, the authenticated checkpoint date is offered through `unproven_newest`; no vault directory or claim is made until the member sends `confirm_unproven`. A healthy local copy is replaced only when its current writes match its authenticated durable checkpoint and the incoming checkpoint is the same or a descendant. Missing local checkpoint metadata, unuploaded edits, local-newer ancestry, and divergent ancestry preserve the local copy. This guard is checked again before claiming and installing the verified file.

After records open, preview hashes come from the restored vault. Previews return first, then requested files and newest originals. The durable restore queue selects eligible rows before limiting the batch. A pass that makes progress continues while eligible rows remain and the window permits it. Excluded rows stay queued and become eligible when the member changes the rule. Small blobs are addressed directly from their hash; larger blobs use their manifest. Chunk authentication and whole-file hash verification precede final installation. Large-file sinks stream to private recovery files rather than buffering a whole original.

Check my backup restores into `<stem>.scratch/`, verifies records, checks required blob names and manifests, and reads back sampled chunks and rotated whole large files. The latest successful check records the file hashes whose required parts were verified in its scope. Free up space requires that proof for each original and companion under the current acknowledged checkpoint or a cryptographically verified descendant of the checked checkpoint. The proof expires after seven days and is withdrawn when catalog continuity fails. Starting a new check invalidates the previous proof. Failed or interrupted checks do not authorize release. The result explains when originals are still waiting and when the check excludes videos. Batch `HeldWholeRequest` reads `blob_state.gateway_confirmed` by indexed hash lookup, independent of another deferred video.

Reconciliation of a missed ledger commit records a conservative edit floor. A forced scan with no write gap preserves existing item proof. Rebuilt blob rows recover available local sources.

Records are current only when `gateway.acked_writes >= vault.writes`. An item's completion also needs its latest edit covered and every required owner hash confirmed. Discovery candidates still pending are reported separately. The screen never calls an imported or hashed file backed up.

A missing retained manifest stops collection before sweeping unless its chunk list has independently verified local provenance. Verified native ingestion and authenticated gateway manifests certify local cache entries with a vault-keyed name. Ordinary cache writes clear that certification. Pending readable ByteStore files can be streamed and checked against their whole hash before collection proceeds. An unauthenticated cached chunk list cannot authorize deletion. A final invalid WAL harvest discards the incremental baseline so the next capture reads all ranges.

Retention keeps the head, 7 daily, 4 weekly, 6 monthly checkpoints, and pinned divergent checkpoints. The collection walk is head-bound and restarts if the head changes. Pending ingest chunks are protected alongside reachable records, blob chunks, and manifests. The gateway independently refuses orphan holds on healthy objects younger than 24 hours, so pre-uploaded chunks cannot be collected while their referencing record is still being committed. A kept tree that cannot be opened stops deletion. When a manifest is missing, collection can protect chunks using a vault-key-certified cached roster. For an excluded file that is still in the local content store, collection can also verify that roster from the local bytes, one chunk per pass. When neither source can prove the roster, the phone holds deletion and reports the unreadable backup.

Routine collection is due every six hours. Incomplete walks resume their saved phase and cursor; after completion the next due call begins a fresh bounded cycle even on the same head, allowing previously young orphan objects to age into collection.

Automatic read-back authenticates a keyed random sample of records and confirmed media objects, using the v5 key context and a persisted counter. A temporary typed SQLite table deduplicates physical records names; 500-row keyset pages select at most 64 references without retaining the full range graph. It reserves the entire read-back memory pool before starting; memory pressure defers the call without advancing its counter, cursor or check timestamp. Missing or damaged objects withdraw confirmation and must be checked or repaired before acknowledging them again. Housekeeping uses the same bounded visitor and temporary SQL marks to retain current, confirmed and pinned metadata, then prunes unmarked cache nodes in SQL. Member copy says what was read and opened, never claims an unchecked vault was verified.

## Proof

Use the matching gates in [land/gate.md](../land/gate.md). The key regressions live in `backup_tree`, `backup_snapshot`, `backup_engine`, `backup_state`, `backup_sim`, `restore_drill`, the core's backup work/volume suites, and native metadata/stream tests. Assert on objects, rows, bytes, query plans, and chunk boundaries; never on elapsed seconds. Linux cannot supply iOS simulator or physical-device evidence.

Restore confirmation carries the exact newest and selected checkpoint names through both words and held-key enrollment. A changed offer requires confirmation again. An unconfirmed initial restore reads metadata only, including when it offers an older root.

Check my backup applies the Photos video setting independently of metering. Note and Document videos remain included in Wi-Fi checks with Videos in Photos off. Any unsealed standalone-video owner keeps shared bytes out of metered checks.
