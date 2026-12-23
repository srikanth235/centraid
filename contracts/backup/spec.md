# Centraid Sync v0 (#1243)

The whole-vault backup and recovery plane for one phone vault and one blind gateway. The [owner rulings in #1243](https://github.com/srikanth235/centraid/issues/1243) supersede #1212 and draft #1242. This is a clean pre-v0 format break: CSB5 objects, Root v7, CBS3 phone state and CGW5 gateway state, with no earlier-format reader or migration path. The vault founding schema and schema digest stay unchanged.

The [backup skill](../../.agents/skills/backup/SKILL.md) holds the enduring product, phone, gateway and screen rules. The structural proofs and required gates are listed in [tests.md](tests.md).

Gateway protocol 3 retains the public runtime incarnation and adds an authenticated per-vault catalog proof. The durable catalog identity, write sequence and hash history survive ordinary restarts. The phone validates its prior proof before writing and retains confirmations only when that history agrees. Catalog rollback, rebuild, recreation, observed damage or uncertain history withdraws proof. Runtime incarnations still fence in-flight acknowledgements. The catalog response proves the phone's previously saved identity, sequence and chain hash against at most 65 retained versions. An unknown or older history withdraws confirmation. Committed object stores and lifts, head changes, delete/undo and writer changes advance that chain inside their SQLite transaction. Duplicate bundles do not advance it. A lost reply is retried idempotently; proof is refreshed after acknowledgement before receipts are committed. The phone rejects an observation if another connection changed its saved proof during the request. Rebuild and observed damage rotate the affected identity, including when rebuilding an existing catalog. A recreated catalog starts from a newly minted database origin. Protocol 3 requires both peers to be updated; pre-v0 founding schemas carry these fields and have no released upgrade compatibility promise.

## Mobile database protection

Android and iOS keep a random 32-byte local storage secret in the device-only secret store under `sqlcipher-root-v1`. The mobile shelf derives separate SQLCipher keys for each vault directory and its backup state. The attached search index shares its vault key. This secret is independent of the recovery seed and stays on the device.

Vaults are created encrypted. A plain SQLite vault from an earlier build is not converted: it does not open, stays on disk as it was, and the app offers restore from the backup. When another vault can open, the app explains that a vault is unavailable or damaged before showing the healthy vaults. A debug launch with a development seed encrypts the sample vaults the scripts place.

When no vault can open, the app offers recovery for damage or a missing or mismatched key. If the original key is lost, recovery uses a separate directory and a new device-only secret under `sqlcipher-recovery-v1`, preserving the original files. A temporary failure to read device storage offers retry.

Gateway records still use the backup key. Recovery reconstructs SQLite pages in a temporary staging file and encrypts the restored database and index with the destination device's key before adoption. The next snapshot checks all ranges because the export changes page layout. The local database setting does not encrypt external media files.

## Owner rulings (2026-12-03)

1. **R1 — One vault, one gateway in v0 (`1 vault ↔ 1 gateway`).**
   - Use Pkarr `CD2` slot `0` derived from `K_backup`, QR or a `XXXX-XXXX` short code. Pair one gateway. There is no fan-out or peer repair.
   - Keep `vault_id`, `gateway_id` (32-byte Ed25519 `EndpointId`), `writer_epoch`, `compare_lineage` and `pinned_checkpoint` to enforce a single writer during lost-phone takeover.

2. **R2 — One pre-v0 format.**
   - Use CSB5 objects and Root v7. [Phone state](../../crates/vault/src/backup/state_ladder/001_founding.sql) (CBS3) and [gateway state](../../crates/gateway/src/server/sql/ladder/001_founding.sql) (CGW5) each have one founding schema. Do not add a migration or reader for an unreleased format.
   - Adopt **keyed deterministic content addressing (`CSB5`)** so any `<= 4 MiB` blob chunk's gateway `Name` is a keyed PRF of its `BLAKE3` plaintext hash (`PRF(K_name, chunk_hash)`), and any `> 4 MiB` blob has one small sealed `BlobManifest` at `PRF(K_name, blob_hash)`.
   - Keep mutable upload state in the phone ledger. `Root` holds only the physical SQLite `RangeTree`, a rolling homomorphic `db_accumulator`, and a canonical 40-byte `BlobSet(hash, size)` mirroring `SELECT hash, size FROM blob`. **Uploading media never mutates `Root` and never calls `SetHead`.**

3. **R3 — Live Photos (`still + motion_blob`) are a single paired photo unit.**
   - `photo.motion_blob` is paired with its parent `photo` (`slot = 'motion'`, inheriting `COALESCE(photo.taken_at, entity.created_at)`).
   - It follows the **photo** transfer policy (eligible over cellular when the member enables cellular for photos) and is **never** excluded by `exclude_videos`.
   - A Live Photo is never counted complete or eligible for `"Free up space"` until **both** `photo.blob` and `photo.motion_blob` are confirmed on the gateway.
   - **Inclusion** follows [`policy_for_owners`](../../crates/vault/src/backup/files.rs). With `exclude_videos` on, omit a hash only when it has owners and every owner is an unsealed standalone Photos video (`photo.form = 'video'`). Note attachments, Documents, revisions, paired motion and sealed Locker fields keep their bytes required even when a standalone video shares the hash.
   - **Metering** is independent. Any unsealed video owner, including a `video/*` Note attachment, Document or video revision, blocks metered transfer of that hash. Motion and sealed Locker bytes (`locker_item_field.value_blob`, `revision_blob` slots `field:*`) do not impose the video block themselves. See the [shared-owner cases](../../crates/vault/tests/suite/backup_owner_work.rs).

4. **R4 — Stream in bounded RAM (`<= 16 MiB`).**
   - Neither SQLite range snapshots nor OS-library / `ByteStore` uploads stage 4 MiB ciphertext files into `<stem>.staging/` on flash storage.
   - `PinnedPages` (`sqlite_dbpage`), `ByteStore`, and native `PhotoKit`/`MediaStore` readers stream directly through a phone-wide bounded `16 MiB` in-memory pipeline to `iroh` QUIC `RpcOp::Bundle`.

5. **R5 — Decouple Plane A (SQLite Records) from Plane B (Blobs), and metadata scan from byte reads.**
   - Native camera-roll discovery (`PhotoKit` / `MediaStore`) enumerates **metadata only** into `state.db` (500-item pages, 180 pages for 90k items, zero file bytes read during discovery).
   - Plane A (`Records`) has reserved QUIC stream priority (`1.5s` coalesce debounce, `10s` max-staleness cap during continuous writes, `0ms` immediate flush on `"Back up now"` and app backgrounding). A 1 GiB video upload on Plane B cannot delay a 64 KiB note edit beyond a single chunk boundary.

6. **R6 — Race-free gateway garbage collection (`MIN_COLLECT_AGE_MS = 24h`).**
   - `centraid-gateway` protects any healthy live object with `now_ms - created_at_ms < 86_400_000` (24 hours) from orphan `Hold` during `Delete`, eliminating races when Plane B streams chunks of a 1 GiB file before `vault.db` commits and publishes the referencing `Root`.

7. **R7 — Use the implementation on `main`.** #1243 supersedes #1242. Carry forward relevant test cases only.

8. **R8 — Assert on counts, rows, bytes, and query plans — never durations.**
   - Per owner ruling of 2026-11-04 ([`AGENTS.md`](../../AGENTS.md)), no test or gate asserts on wall-clock seconds.


## Architecture

Drawn from **Litestream v0.5 (LTX)** (physical WAL range snapshots + homomorphic rolling DB checksum + max-staleness flush), **Immich** (fast metadata-only mobile enumeration + monotonic watermarks), **Ente** (decoupled streaming chunk AEAD + stuck/video bypass), **Syncthing** (bounded in-memory pipeline semaphore + block holdings exchange), and **Kopia** (256 MiB packfiles + 24h young-object GC protection).

```text
┌────────────────────────────────────────────────────────────────────────────┐
│                        VAULT.DB (Single Source of Truth)                   │
│  Entities, Notes, Docs, Photos (blob, motion_blob), Derivatives (thumb),   │
│  Locker (sealed), Revisions (revision_blob), Trash  ──►  blob(hash, size)  │
└───────────────┬───────────────────────────────────────────┬────────────────┘
                │ WAL frames -> dirty 64 KiB ranges         │ CommitBackupDelta
                ▼                                           ▼ (vault.writes = W)
┌───────────────────────────────────────┐   ┌────────────────────────────────┐
│   PLANE A: RECORDS (Reserved Priority)│   │  PLANE B: BLOBS (Async Stream) │
│ • PinnedPages streams dirty 64 KiB    │   │ • Partial-indexed state.db     │
│   ranges -> zstd+AEAD -> QUIC         │   │   queue (Tier 0 -> 1 -> 2 DRR) │
│ • Updates 2-level RangeTree +         │   │ • 1-pass read -> BLAKE3 + seal │
│   db_accumulator + BlobSet(hash,size) │   │   4 MiB chunks -> QUIC stream  │
│ • Publishes signed SetHead (CAS)      │   │ • > 4 MiB: 1 BlobManifest (8K) │
│ • Debounce 1.5s, max-age 10s, bg 0ms  │   │ • NEVER rewrites Root/SetHead! │
└───────────────────┬───────────────────┘   └───────────────┬────────────────┘
                    │                                       │
                    ▼                                       ▼
┌────────────────────────────────────────────────────────────────────────────┐
│                 BLIND GATEWAY (iroh QUIC + CGW5 Packfiles)                 │
│  • Signed Head -> Root v7 { db_meta, db_acc, range_tree, blob_set }        │
│  • Keyed Content-Addressed Pack Store (24h MIN_COLLECT_AGE_MS lease):      │
│      - Records/Tree nodes:   PRF(K_name, "node"     || prof || blake3(p))  │
│      - Blob Chunks (<=4MiB): PRF(K_name, "chunk"    || chunk_blake3)       │
│      - Large Manifest(>4MiB):PRF(K_name, "manifest" || blob_blake3)        │
└────────────────────────────────────────────────────────────────────────────┘
```

### 1. Sealed Object Format: `centraid-sealed/5` (`CSB5`) & `BlobManifest`

Per-vault keys from `root_key = seed / vault'(i) / root'`:
```text
K_backup = derive_key("centraid backup v5 root",   root_key)
K_name   = derive_key("centraid backup v5 name",   K_backup)
K_obj    = derive_key("centraid backup v5 object", K_backup)
K_nonce  = derive_key("centraid backup v5 nonce",  K_backup)
```

Object classes (`u8`) and deterministic `Name` derivation (`32 bytes`, opaque to gateway):
- **`KindTag = 1` (`RecordsNode` — SQLite 64 KiB ranges, `Root`, `RangeNode`, `BlobSetNode`):**
  - `prof`: `1 = Zstd157L3` (used when `zstd_3(p).len() < p.len()`, else `flags = 0`), `0 = Raw`.
  - `p_hash = blake3(p)`
  - `name = blake3_keyed(K_name, "csb5-node" || u8(prof) || p_hash)`
- **`KindTag = 2` (`BlobChunk` — any file `<= 4 MiB`, or any `4 MiB` slice of a file `> 4 MiB`):**
  - `prof = 0` (`Raw` only; never compressed).
  - `chunk_hash = blake3(chunk_plaintext)` (`len <= CHUNK_BYTES = 4,194,304`).
  - `name = blake3_keyed(K_name, "csb5-chunk" || chunk_hash)`
  - **Key property:** For any blob in `vault.db` with `blob.size <= CHUNK_BYTES`, `chunk_hash == blob.hash`! Its gateway `Name` is computed in `O(1)` directly from `blob.hash` and `K_name` with zero tree lookups and zero stored `Ref`s.
- **`KindTag = 3` (`BlobManifest` — required iff `blob.size > CHUNK_BYTES`):**
  - `prof = 0` (`Raw`).
  - Plaintext body: `"CBM1" (4B) || blob_hash (32B) || u64be(total_size) (8B) || u32be(chunk_count) (4B) || [chunk_hash_i (32B); chunk_count]`. (For a 1 GiB file = 256 chunks = `8,240` bytes; supports `floor((4 MiB - 48) / 32)` chunks, just under 512 GiB, in a single manifest object.)
  - `name = blake3_keyed(K_name, "csb5-manifest" || blob_hash)`

Framing & AEAD (`Padmé` length hiding kept from `CSB4`, `MIN_INNER_BYTES = 64`, `CHUNK_BYTES = 4,194,304`):
```text
inner_header = flags (1) || kind_tag (1) || prof (1) || u32be(len(body)) (4)     // 7 bytes
padded_inner = inner_header || body || 0x00 * (padme_len(7 + len(body)) - (7 + len(body)))
aad          = "CSB5" || u8(5) || vault_id (32) || kind_tag (1) || name (32)     // 70 bytes (binds vault_id!)
nonce        = blake3_keyed(K_nonce, aad || blake3(padded_inner))[0..24]         // 24B SIV nonce
object       = "CSB5" || u8(5) || nonce (24) || XChaCha20-Poly1305(K_obj, nonce, aad, padded_inner)
digest       = blake3(object)
```
Strict verification on `open`: verify magic `"CSB5"` & version `5`, AEAD tag with `vault_id`-bound `aad`, zero padding bytes, deterministic SIV `nonce`, `BLAKE3(plaintext) == expected_chunk_hash` (for `BlobChunk`) or internal `blob_hash` + `total_size` match (for `BlobManifest`), or `RecordsRef { name, digest, len, prof }` match (for `RecordsNode`). Pin vectors in `contracts/crypto/sealed5-vectors.json`.

---

### 2. Snapshot Tree (`Root v7` = `RangeTree` + `db_accumulator` + `BlobSet`)

Every node in `Root v7` is `KindTag::RecordsNode`:
- **`Root`:**
  - `writes: u64`, `user_version: u64`, `page_size: u64`, `page_count: u64`, `schema_digest: [u8; 32]`, `taken_at_ms: u64`
  - `db_accumulator: [u8; 32]` — homomorphic rolling tag over all SQLite ranges `0..range_count`:
    - Define per-range tag `tag(i, range_bytes) = blake3("centraid-db-range-v1" || u64be(i) || range_bytes)` interpreted as `[u64; 4]` little-endian.
    - `db_accumulator` is the lane-wise wrapping `u64` sum (`wrapping_add` / `wrapping_sub`) over `i in 0..range_count`. Updated in `O(dirty ranges)` on every incremental snapshot (`acc = acc - tag(i, old_hash_seed) + tag(i, new_bytes)` by storing `range_tag: [u8; 32]` per range in `state.db`!). Verified on **every** restore.
  - `range_root: RecordsRef` — root of the 2-level 1024-way `RangeTree` (`RangeBranch` -> `RangeLeaf` of up to 1024 `RecordsRef`s of 64 KiB each; 1 leaf covers 64 MiB, 2 levels cover 64 GiB).
  - `blob_set_root: RecordsRef` — root of the canonical 256-way Radix tree of **`(hash: [u8; 32], size: u64)`** (`LEAF_MAX = 256` splits by next byte of `hash`; canonical collapse to a leaf when subtree total `<= 256`, including every `<= 64` subtree, so shape is history-independent and matches full rebuild byte-for-byte). Each `BlobSetNode` carries `BlobSetStats { blob_count: u64, total_bytes: u64 }`.
  - `parent_root: Option<Name>`, `ancestors: Vec<Name>` (`<= 64`).

---

### 3. Plane A: SQLite Snapshot, WAL Discipline, and Restore

1. **Zero-Spool Pinned Capture:**
   - Open `PinnedPages` (`SQLITE_OPEN_READ_ONLY`, `wal_autocheckpoint = 0`).
   - Compute `dirty_ranges` = `wal::frames_after(last_consumed_wal_offset)` $\cup$ `state.dirty_range` $\cup$ tail growth/truncation ranges.
   - Load **only** touched `RangeLeaf` nodes (`dirty_idx / 1024`) from `state.db`, read dirty 64 KiB ranges via `sqlite_dbpage`, update `db_accumulator`, seal new range chunks + touched `RangeLeaf`s + `Root`, and stream missing `RecordsNode`s directly over Plane A's QUIC stream (`<= 4 MiB` RAM buffer).
   - If an initial full upload on a slow link holds `PinnedPages` while concurrent writes push `-wal` past `32 MiB`, abort the pass cleanly (all uploaded range chunks stay live on the gateway under their `24h` lease), fold WAL into `dirty_range`, re-pin, skip already-held ranges via `Exists`, and finish.
2. **Persistent `disk_mark` Across Wakes (No Cold-Wake Full Scan):**
   - `disk_mark` hashes `(dev, ino, main_len, mtime_ns, ctime_ns, page_1_bytes[0..4096])` (which includes SQLite's file change counter at bytes `24..28`).
   - On `Vault` open (`fresh_open`), if `live_disk_mark == state.saved_disk_mark`, **trust incremental WAL tracking** — never force a full DB or blob scan on background wakes! Force a full range verify only when `saved_disk_mark` is `None` or mismatches `live_disk_mark`, or during explicit `"Check my backup"`.
3. **Non-Blocking Checkpoints:**
   - Use `PRAGMA wal_checkpoint(PASSIVE)` after ordinary snapshots (tracking exact WAL salt + frame offset consumed so uncheckpointed frames before the offset are not re-read, and active readers never trigger `busy` fallbacks).
   - Run `PRAGMA wal_checkpoint(TRUNCATE)` only when `-wal >= 16 MiB` (`4,096` frames); if `busy != 0`, keep `dirty_range` durable and retry `TRUNCATE` on a later idle turn without clearing `disk_mark` or re-parsing already-folded frames on every commit!
4. **Restore (`R3` Order):**
   - Fetch `Root`, its range branch and one lazy range leaf at a time; stream 64 ranges/batch into `<target>.restore-partial`. A bounded bitmap records completed ranges and the private restore CBS3 cache holds verified metadata. Verify `page_size`, `page_count`, `db_accumulator`, `PRAGMA quick_check`, `SCHEMA_DIGEST`, and bidirectional `entity` ↔ host row consistency before installation. Quiesce the live writer, recheck local edits, atomically install `vault.db`, reopen retained handles and rebuild `<stem>.index.db`.
   - With `vault.db` open locally, restore previews/thumbnails (`derivative.out`) via `PRF(K_name, out_hash)`, user-tapped documents/attachments/photos on demand, and remaining originals newest-first in the background.

---

### 4. Incremental Change Capture & Unified Sync Ledger (`CBS3`)

1. **Hook inside `Vault::commit` (`crates/vault/src/log/guard.rs`):**
   - Zero extra tables in `vault.db` (`001_baseline.sql` and `SCHEMA_DIGEST` stay untouched).
   - Inside `Vault::commit`, record `CommitBackupDelta { writes: u64, blobs_added: Vec<([u8; 32], u64)>, blobs_removed: Vec<[u8; 32]>, touched_entities: Vec<[u8; 16]> }` from the transaction's mutations on `blob`, `derivative`, `RENTERS`, `entity`, and `revision_blob`.
   - Immediately after `vault.db` `COMMIT`, apply `CommitBackupDelta` to `state.db` in one transaction advancing `applied_vault_writes = writes`.
   - **Crash recovery:** On `Core` open (or before snapshot), compare `SELECT writes FROM vault WHERE id = 1` against `state.applied_vault_writes`. If equal (every normal wake), `0` vault scan queries run. If unequal (process killed in the microsecond window between `vault.db` `COMMIT` and `state.db` `COMMIT`), run `reconcile_from_vault()` (streaming merge over `blob` and `RENTERS`) and set `applied_vault_writes = vault.writes`.

2. **`state.db` (`CBS3`) tables and indexes:**
   - The authoritative schema is [`001_founding.sql`](../../crates/vault/src/backup/state_ladder/001_founding.sql). `gateway_singleton` enforces one gateway; `sync_meta` carries applied vault writes, the current physical checkpoint, disk mark, WAL cursor, accumulator, policy and discovery counters.
   - `blob_owner` covers every renter and derivative output. `blob_state` carries size, tier, folded policy, source, retry state, and independent gateway confirmation. Partial ready and retry indexes select bounded pages; small assets have their own indexed queue.
   - Free up space pages native item IDs through the `local_os_item` expression index. All versions sharing the prefix before `#` must be unedited and covered by the latest successful check. The phone rechecks confirmations, ownership, required parts and retention rules within the same ledger snapshot. The result limit bounds the selection. Computing the exact eligible byte total still visits all eligible groups.
   - `local_bytes` records actual ByteStore and OS locations. ByteStore availability takes precedence over a stale OS locator, so a shared Note/Document asset cannot be wedged by a deleted camera-roll reference.
   - `discovery_candidate` persists metadata and paired roles before the native cursor advances. `blob_manifest_cache` stores ordered chunk hashes for large files. `partial_ingest` keeps at most 64 verified resume records, including prefix/boundary proofs and a bounded BLAKE3 frontier; one is saved every 16 MiB, so a smaller file is read again from its start.
   - One pass asks for up to 8 camera roll photographs from one lane, within that lane's credit. What was read waits in memory until the pass has their previews, then settles in this order: blob rows, ledger, `follow.camera_roll`, candidates done. A kill before that leaves every candidate undone, and its photos are read again; a sealed chunk the gateway already holds is not sent again.
   - Range tags, pending range references, dirty ranges, and authenticated node cache support incremental records capture. `gc_meta`, `gc_queue`, and `gc_keep` persist a bounded head-bound collection walk.

---

### 5. Two-Stage Native Discovery & Unified Rust Pipeline (Plane B)

1. **Stage 1 — Fast Native Metadata Enumeration (`PhotoKit` & `MediaStore`):**
   - `RoomStore.swift` and `CameraRollFollowReader.kt` enumerate asset metadata **only** (pages of 500, zero file byte reads, no 128 MiB page byte cap).
   - Persist `discovery_candidate` rows into `state.db` *before* advancing `PHPersistentChangeToken` / `MediaStore` cursor. Handle PhotoKit boundary disappearance and Android generation tokens cleanly; partial/limited permission never implies deletion (`gone_at` rules from #1219 preserved).
2. **Stage 2 — Single-Pass Ingest + Seal + Upload (`1.0x` File Read):**
   - The shared Rust content pipeline and engine drive ByteStore and native streams. The screen conductor coalesces records separately from media work; no ciphertext staging directory or per-gateway fan-out remains.
   - **Phone-wide `16 MiB` memory bound:** Rust reservations are capped at 13 MiB, leaving room for native frames. Records reservations take priority over new media allocations.
     - A producer streams a file from `ByteStore` or native `StreamAsset`, accumulates a 4 MiB slice, computes `chunk_hash = BLAKE3(slice)`, updates whole-file `BLAKE3` and seals `CSB5` in memory. Native C-ABI frames are bounded at 512 KiB; PhotoKit's producer queue is bounded at 512 KiB.
     - Groups up to `32` small chunks or `2` x `4 MiB` chunks (`<= 8 MiB` bundle) -> runs `RpcOp::Exists` -> streams missing frames in `RpcOp::Bundle` **while the producer prepares the next chunk**. Owned buffers retain their memory permits through transport acknowledgement; up to three large chunk allocations fit the shared budget.
     - For new camera-roll items, once original + paired `motion_blob` (if Live Photo) + thumbnail finish streaming, commit the complete paired candidate atomically into `vault.db` (`follow.camera_roll`). Offline imports hash + generate thumbnail into `vault.db` and cache `blob_manifest_cache` in `state.db` so later Wi-Fi upload skips re-hashing metadata. Derivative requests use the hash of the staged original and back off failed renders, so a failed preview cannot force another original-byte read. Local discovery stays eligible when no gateway can accept uploads. Disconnect retires pending discovery and cancels in-flight readers.
   - **Fair Scheduling & Preemption (evaluated at every `8 MiB` bundle boundary):**
     1. **Plane A (`Records`)** runs over its own QUIC stream when the member's network rule permits it; explicit `Back up now` permits Records on a metered link while originals still follow their transfer policy. Plane B yields at a chunk boundary for an urgent Records flush.
     2. **`Tier 0` (Thumbnails/Previews)** -> **`Tier 1` (Notes, Docs, Locker, Avatars)**, prioritizing `size <= 4 MiB` first so a small attachment added during a 1 GiB PDF upload finishes at the next 8 MiB boundary.
     3. **`Tier 2` (Camera Roll):** **80/20 Deficit Round-Robin** — `64 MiB` byte quantum to newest-first (`taken_at_ms DESC`), `16 MiB` byte quantum to oldest-first (`taken_at_ms ASC`) so old 1 GiB videos make steady progress without starving recent photos.
   - The byte quanta are shared by ByteStore and native sources. Pausing retains native source identity, cursor and staging id across aligned quanta, so preemption does not reread the prefix. Two paused readers and one active reader fit the phone-wide native allowance. Cold restarts still verify the durable prefix and boundary proofs before seeking.
3. **Verified Restart (`partial_ingest` + `blob_manifest_cache`):**
   - For files with known `chunk_hashes` (`ByteStore` or previously hashed files): check `Exists` on gateway; seek directly to `first_missing_chunk * 4 MiB` on seekable sources, verify `BLAKE3(slice) == expected_chunk_hash`, seal, and upload.
   - For interrupted first-time reads of `> 4 MiB` OS files: sequential providers (`PhotoKit`) replay from offset 0, hash 4 MiB slices, skip AEAD sealing & upload for gateway-held slices, and resume sending at the unheld suffix; seekable descriptors (`MediaStore` / local file) verify `(version_token, declared_size)` + `first_64k_hash` + `boundary_64k_hash` at `offset - 64 KiB` before seeking and restoring `blake3_frontier` (falling back to offset 0 on any mismatch).

---

### 6. Gateway (`CGW5`), Retention GC, Check, and Honest Status

1. **Gateway (`crates/gateway`):**
   - Reset ladder to clean `CGW5` `001_founding.sql`.
   - Enforce **`MIN_COLLECT_AGE_MS = 86_400_000` (24h)**: `Delete` skips putting live healthy objects (`damaged_at_ms IS NULL`) with `now_ms.saturating_sub(created_at_ms) < MIN_COLLECT_AGE_MS` into `Hold` (returning them as `ProtectedYoung` / ignored rather than failing the batch), and `Objects` includes `created_at_ms` so the phone's GC skips young objects upfront.
   - Fix `state.journal`: append `JournalEntry::Unhold` in both `PutOutcome::Lifted` (`rpc.rs`) and `operator_undo` (`operator.rs`), tested via `rebuild-catalog` round-trip.
   - Simplify `CD2` discovery table/RPC to slot `0` only.
2. **Phone Retention & Verification:**
   - Resumable GC walk in `state.db` binds to `target = head.name` (resetting if `head` advances) and unions `kept_roots` (`7 daily, 4 weekly, 6 monthly + head + pinned_checkpoint`) with all `partial_ingest` and uncommitted chunk names.
   - Routine collection has a six-hour maintenance interval. A completed walk starts a fresh bounded cycle when next due, even if the Records head is unchanged, so young orphan objects can age into collection after media-only work.
   - `"Check my backup"` restores `Root` + `RangeTree` into `<stem>.scratch/`, runs full DB checks, checks presence of all in-scope `BlobSet` hashes, manifests and their chunks (required files eligible on the current connection), and reads back sampled chunks and rotated whole large originals. Presence, sampled reads and whole-file reads are separate evidence. The successful checkpoint and sampling cursor commit together after the final cancellation check.
   - A check for the paired gateway clears the previous release evidence before reading files. Paged `checked_blob` rows are provisional until the check succeeds. Failure or cancellation discards them. After a crash, the absent success marker still blocks release. An explicit request for a different gateway returns `NOT_RUN_NOT_PAIRED` and leaves the paired gateway’s evidence intact.
   - A pass and the member’s check take turns (`phone/turns.rs`). The check goes first: a running pass stops at its next cancellation point, no pass or library stream starts until the check is over, and the pass conductor then goes on with the run it held. Records still flush. A file the phone never got confirmed is waiting, not missing. After a check that found damage every absent file counts as missing until a fresh copy opens.
3. **Honest Item-Level Status (`crates/core/src/phone/status.rs`, `crates/screens/src/backup/`):**
   - `BackupHealth` derives the summary and device row from one read transaction on CBS3. The gateway row is the sole source of the previous pass’s notes for both the next pass and the status card. A missing token requires pairing again. A refused writer claim or unreadable checkpoint blocks publishing and records a refusal. The phone logs a warning if it cannot open the checkpoint. A later pause supersedes a stale refusal in both the device row and waiting reasons.
   - Records recoverable iff `gateway.acked_writes >= vault.writes` (explicitly surface pending local edits when `vault.writes > acked_writes`, and incomplete discovery when `discovery_candidate` has unprocessed items).
   - Item complete iff `acked_writes` covers the item's latest edit **and** every required `blob_owner` hash (`still + motion_blob` for Live Photos; all attachments for Notes/Docs; all `value_blob`s for Locker) has `gateway_confirmed = 1`.
   - Batch `HeldWholeRequest` queries `blob_state.gateway_confirmed == 1` directly in `O(k)` indexed lookups.

---
