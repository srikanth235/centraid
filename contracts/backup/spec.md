# Backup plane spec (#1209, #1212)

The one design document for the sovereign backup plane ([#1209](https://github.com/srikanth235/centraid/issues/1209), redesigned in [#1212](https://github.com/srikanth235/centraid/issues/1212)). v0 has nothing to stay compatible with: no reading old backups, no upgrade path.

The decisions that outlive this design (E1 to E14: keys and signed records, ordering, takeover, held deletes, the directory, sampling, token storage, housekeeping) live in the [`backup` skill](../../.claude/skills/backup/SKILL.md), cited here by their old numbers.

## 1. Rulings

- **R1. One vault per phone in v0.** Everything stays vault-scoped so a second vault later is a feature, not a migration: the vault id is in every key derivation, device-state file, token, gateway namespace, packfile directory and route; sealing keys are per vault; nothing deduplicates across vaults. Restore on v0 probes vault index `0` directly instead of scanning `GAP = 20` derived indices.
- **R2. A chunk is at most 4 MiB** (`CHUNK_BYTES = 4,194,304`). Vault ranges are 64 KiB (`RANGE_BYTES = 65,536`).
- **R3. Restore order:** records first (the vault opens), then thumbnails (the library is browsable), then originals, newest first (by `COALESCE(photo.taken_at, entity.created_at)`), streamed in the background or on open.
- **R4. Warn before deleting a photo no gateway holds whole.** The member can still delete. "Holds whole" is tested in `O(depth)` via `tree::lookup_entry` over each non-superseded gateway's `oroot` (§6.6).
- **R5. The core owns checkpoints.** Automatic checkpointing is off (`wal_autocheckpoint = 0`, structural rule enforced) on every connection to the vault file; the core checkpoints after a snapshot, and folds oversized WALs into the persistent `dirty_range` set when unpaired or offline (§5).
- **R6. Sealing is deterministic, length-padded, and class-aware** (§2, `centraid-sealed/4`).
- **R7. Only the engine confirms.** Nothing an OS transport reports marks anything stored, and neither `troot` nor `oroot` confirms while any in-scope entry of its class lacks sealed chunk refs.
- **R8. Assert on counts, never durations.**

## 2. Objects: `centraid-sealed/4` (`CSB4`)

Every stored object (vault range, tree node, thumbnail chunk, original chunk) is one sealed chunk of at most `CHUNK_BYTES` plaintext.

Keys (per vault: `root_key` is `seed / vault'(i) / root'` from the 24 words, so two vaults never share a key; `BackupKeys::from_root` kept):

```
K_backup = derive_key("centraid backup v2 root",   root_key)
K_name   = derive_key("centraid backup v2 name",   K_backup)
K_obj    = derive_key("centraid backup v4 object", K_backup)
K_nonce  = derive_key("centraid backup v4 nonce",  K_backup)
```

For a chunk's plaintext `p` (`len(p) <= CHUNK_BYTES`), class byte `c` (`1 = records`, `2 = thumbnails`, `3 = originals`), and encoding profile `prof` (`0 = Raw`, `1 = Zstd157L3`; `Records` defaults to `Zstd157L3`, media classes require `Raw`):

```
name         = blake3_keyed(K_name, "obj4" ‖ c ‖ prof ‖ p)                     32 bytes
(body, flags)= if c == 1 && prof == 1 && len(zstd_3(p)) < len(p)
                   { (zstd_3(p), 0x01) }
               else
                   { (p,         0x00) }
inner_len    = 7 + len(body)
padded_len   = padme_len(inner_len)                                            64 ..= 7 + CHUNK_BYTES
padded_inner = flags (1) ‖ c (1) ‖ prof (1) ‖ u32be(len(body)) (4) ‖ body ‖ 0x00 * (padded_len - inner_len)
aad          = "CSB4" ‖ u8(4) ‖ c ‖ name                                       38 bytes
nonce        = blake3_keyed(K_nonce, aad ‖ blake3(padded_inner))[0..24]        24 bytes
object       = "CSB4" ‖ u8(4) ‖ nonce ‖ XChaCha20-Poly1305(K_obj, nonce, aad, padded_inner)
digest       = blake3(object)                                                  32 bytes
```

Where `padme_len(L)` (Padmé length padding, ≤ 12% overhead on small objects above `MIN_INNER_BYTES = 64`, ≤ 3% on multi-kilobyte objects, and 0% at full `CHUNK_BYTES`):

- If `L <= 64`: `64`.
- Else: `e = ilog2(L)`, `s = ilog2(e) + 1`, `last_bits = e - s`, `mask = (1 << last_bits) - 1`, `((L + mask) & !mask).min(7 + CHUNK_BYTES)`.

Properties and strict verification:

- Outer wire header is `"CSB4" (4) ‖ u8(4) (1) ‖ nonce (24)` = 29 clear bytes (`OUTER_HEADER_BYTES = 29`, `INNER_HEADER_BYTES = 7`, `TAG_BYTES = 16`). Neither `flags`, `class`, nor `profile` appears in clear on the wire; exact file lengths are hidden in Padmé buckets.
- Minimum object length is `MIN_OBJECT_BYTES = 29 + 64 + 16 = 109` bytes; maximum object length is `MAX_OBJECT_BYTES = CHUNK_BYTES + 52 = 4,194,356` bytes (`OVERHEAD_BYTES = 52` in `centraid_media::sealed`, mirrored as `SEAL_OVERHEAD_BYTES = 52` in `centraid_gateway::rules::limits`).
- Class-aware compression & byte-exact repair: `Class::Thumbnails` and `Class::Originals` (already entropy-coded JPEG/HEIC/WebP/MP4/PDF) require `EncodingProfile::Raw` and never run `zstd` (`flags` must be `0x00`). `Class::Records` uses `EncodingProfile::Zstd157L3` (`zstd` level 3 when strictly shorter, `flags = 0x01`) or `EncodingProfile::Raw`. Binding `profile` into `name`, AEAD `aad` (via `name`), inner header, and `Ref` lets older checkpoints repair byte-for-byte across future encoder upgrades.
- Same `p`, `c`, and `prof` in the same vault always give the same `name`, `object`, and `digest`.
- `contracts/crypto/sealed4-vectors.json` and `contracts/crypto/chunk-digest-vectors.json` pin derived keys, profiles, Padmé lengths, names, nonces, objects, and digests.
- `open(keys, ref, object)` checks in order: `object.len() == ref.len` within `[MIN_OBJECT_BYTES, MAX_OBJECT_BYTES]`; `blake3(object) == ref.digest`; magic `"CSB4"` and version `4`; AEAD tag under `(K_obj, nonce, aad)` with `aad` built from `ref.class` and `ref.name`; unknown `flags` bits refused; `inner_class == ref.class`; `inner_profile == ref.profile` (and `Raw` for media classes); `flags == 0` when `ref.class != Records` or `ref.profile == Raw`; `body_len <= CHUNK_BYTES` and `padded_inner.len() == padme_len(7 + body_len)`; every padding byte in `padded_inner[7 + body_len..]` equal to `0`; SIV `nonce == blake3_keyed(K_nonce, aad ‖ blake3(padded_inner))[0..24]`; bounded decompression when `FLAG_ZSTD` is set with `len(plaintext) > body_len` enforced; recomputed `name_of_with_profile == ref.name`. Any mismatch returns `Damaged`.
- A ref to an object is `{name: 32, digest: 32, len: u32 (sealed length), class: u8, profile: u8}` (`REF_BYTES = 70` bytes).

## 3. The tree (manifest v6)

Tree nodes are objects of class `records`. Encoding: the signing scheme's canonical form (`u32be(len) ‖ bytes` per field, unsigned integers `u64be`, signed timestamps `i64be`, lists prefixed with `u32be(count)`), first field a node-kind tag and `u8(6)`.

```
Root        writes, user_version, page_size, page_count, taken_at_ms (u64),
            census (table → rows), db_hash (or none: §5), range_leaves: [Ref],
            blobs: Ref, directory: Ref, parent_root: Option<Name>,
            ancestors: [Name] (≤ MAX_ANCESTORS = 64)
RangeLeaf   first_range_index, [Ref] (≤ 1024 ranges, 64 KiB each, class records)
BlobsNode   depth, prefix, stats: BlobsStats,
            either children: [(u8, Ref)] / [Ref] (≤ 256, by the next byte of h)
            or entries: [Entry] (≤ 256, sorted by h); a leaf over 256 splits by the next byte
BlobsStats  orig_files, orig_bytes, thumb_files, thumb_bytes,
            unheld_orig_files, unheld_orig_bytes,
            unheld_thumb_files, unheld_thumb_bytes,
            excluded_orig_files, excluded_orig_bytes (all u64)
Entry       h (content hash, 32B), kind: EntryKind (u8: 1=Original, 2=Thumbnail, 3=ExcludedOriginal),
            size (u64), media_type (utf8), taken_at_ms (i64be, signed),
            original: [Ref] (class originals), thumbnail: [Ref] (class thumbnails)
Directory   v2 as the skill's E8 (phone.md, "Restore"; gateways by 32-byte Ed25519 EndpointId, optional relay_url, relay_custom, direct addrs, labels; no cert/pin, never a token)
```

- **Immutable checkpoint ancestry:** `Root` carries `parent_root` (the immediate predecessor checkpoint root name) and a bounded deduplicated `ancestors` list (up to `MAX_ANCESTORS = 64` earlier ancestor checkpoint names) so lineage remains verifiable even after intermediate unkept snapshots are pruned. `tree::compare_lineage(a_name, a, b_name, b) -> LineageOrder` (`Same`, `FirstNewer`, `SecondNewer`, `Divergent`) orders checkpoints by cryptographic ancestry rather than relying on `(epoch, generation, writes)`.
- Every `BlobsNode` carries rolled-up `BlobsStats` equal to the exact sum of its children's or entries' stats; `Node::decode` verifies leaf `BlobsStats` against its entries, and full tree traversal (`entries_of`) verifies internal branch `BlobsStats` against their children so counts are structural.
- Sublinear Merkle operations over `NodeSource`:
  - `stats_of(source, blobs_ref) -> BlobsStats`: `O(1)` (1 node read).
  - `lookup_entry(source, blobs_ref, h) -> Option<Entry>`: `O(depth)` radix walk by bytes of `h` (1–3 node reads at 90,000 photos).
  - `diff_entries(source, old_blobs, new_blobs)` and `assemble_incremental`: skips identical `Ref` subtrees in `O(Δ log N)`.
  - `reachable_names(source, roots, visited_nodes)`: memoizes visited tree node `Name`s across snapshots so retention over kept and pinned roots visits shared subtrees once.
- Capture-time ordering: `Entry.taken_at_ms` is signed `i64` (preserving pre-1970 EXIF timestamps) sourced from `COALESCE(photo.taken_at, entity.created_at)` for photos and photo derivatives.

## 4. Gateway protocol & storage (`CGW4`, protocol 1)

Transport is **`iroh 1.5.0` QUIC** (`ALPN = "centraid-backup/1"`). A gateway's long-lived identity is a 32-byte Ed25519 key (`endpoint.key`, mode `0600`) whose public key IS both its iroh `EndpointId` and its protocol `GatewayId` (64 lowercase hex); iroh's TLS 1.3 handshake authenticates `GatewayId` directly with no X.509 certificate or separate pin. `Info` answers `protocol: 1` and includes `label: String` (the gateway's configured `--name` or clean hostname). One namespace per vault id.

- **Framed bidirectional QUIC RPC:** each call opens one bidirectional QUIC stream carrying `u32be(header_len) ‖ json(RpcRequest)` and answering `u32be(header_len) ‖ json(RpcResponse)`. `RpcOp::Bundle` streams raw `rules::bundle` frames `name (32) ‖ digest (32) ‖ u32be(len) ‖ object` up to `MAX_BUNDLE_BYTES` (256 MiB) immediately after the request header; `RpcResponse::Object` streams raw object bytes and `RpcResponse::FetchStream` streams `rules::bundle` frames after the response header.
- **`MAX_OBJECT_BYTES`** = `CHUNK_BYTES + 52` (`4,194,356` bytes).
- **Client-generated bearer tokens & status-aware retry:** the phone generates its 32-byte `Token`, saves it to the device secret store and reads it back before sending `Pair`, and binds `token_hash = blake3(token)` into `pair_preimage` / `claim_preimage` and `PairRequest`. `Paired` returns `token_hash` (never the raw bearer token). An exact retry of `Pair` returns the token's current status: `Paired` if active (without bumping `writer_epoch`), `Moved` carrying the standing claim if superseded, or `Unauthorized` if revoked.
- **Append-only packfile store, journal & catalog rebuild (`CGW4`)**:
  - Gateway `state.db` carries `application_id = CGW4`. `head` is normalized to `(vault, name, set_at_ms)` joining `snapshot`, and the `object` table records `(vault_id, name, digest, size, pack_id, pack_pos, state, created_at_ms, held_at_ms, purge_after_ms)`.
  - Accepted `Head`, `Claim`, `Hold`, and `Unhold` transitions are mirrored to a signed append-only `state.journal` alongside the packfiles.
  - Bundle arrivals append sequentially into staged packfiles under `staging/<pack_id>.pack` and promote into `packs/<vault_id>/<pack_id>.pack` (rotating around 256 MiB). On bundle stream completion or early disconnect, the staged packfile is `fsync`ed once, atomically renamed, and all completed frames commit in one SQLite `BEGIN IMMEDIATE … COMMIT` transaction; any truncated trailing frame is truncated/ignored before commit so no `object` row ever points past durable bytes.
  - `GetObject`, ranged `GetObject`, and `Fetch` serve slices directly by `(pack_id, pack_pos, size)` via `pread` / positioned read without per-object `open`/`close` storms.
  - Scrub hashes pack regions sequentially, and the housekeeping sweep compacts sparse packfiles once ≥ 50% of a packfile's bytes belong to purged objects (rewriting live objects to a new packfile, `fsync`ing, atomically remapping `object` rows in SQLite, and unlinking the old packfile).
  - **Read-only recovery mode & rebuild:** if the catalog database is missing or corrupt on startup, the gateway enters read-only recovery mode (`is_recovery_mode`), refusing mutations and pausing destructive sweeps while still serving reads and `PairKind::Read` grants until the operator runs `centraid-gateway rebuild-catalog` to reconstruct `catalog.db` from packfiles and `state.journal`.
- **Three-tier `--relay` policy & reachability**:
  - `centraid-gateway serve`, `pair`, and `install` accept `--relay <default|url|off>`: `default` uses the public iroh relay + Pkarr for NAT traversal and hole punching; `--relay <https://...>` pins a member-run custom relay (`relay_custom = true`); `--relay off` disables relays for LAN-direct-only operation.
  - `serve` and `pair` also accept `--name <label>` (persisted/used as default label, falling back to clean hostname) and repeatable `--announce <host:port>` (appended to advertised direct UDP/QUIC address hints).
  - Address discovery ranks RFC1918 LAN (`192.168.0.0/16`, `10.0.0.0/8`) and Tailscale CGNAT (`100.64.0.0/10`) ahead of `172.16.0.0/12` Docker bridges, and `refresh_destination` preserves DNS/`.local` hostnames alongside discovered IP literals.
- **Pairing (`PairPayload` v3, short codes) & per-gateway blind Pkarr discovery slots (`CD2`)**:
  - `PairPayload` v3 carries `{"v":3,"gw":"<64 hex>","relay"?,"addrs":[...],"secret","exp_ms","label"?}` (no `pin` or certificate DER; `addrs` may be empty when `relay` is set).
  - Universal 8-character Crockford Base32 short pairing codes (`XXXX-XXXX`, 40-bit random secret) deterministically derive a single-use Pkarr rendezvous Ed25519 keypair and XChaCha20-Poly1305 key/nonce sealing `PairPayload` v3 in a `"CP1"` envelope, published over encrypted Pkarr with LAN mDNS fallback so a member can pair from anywhere without scanning a QR.
  - **Per-gateway blind Pkarr discovery slots (`"CD2"`, `MAX_DISCOVERY_SLOTS = 8`):** the phone derives `8` independent Pkarr keypairs and encryption keys from `K_backup` (slots `0..8`), encodes each gateway's compact binary + base64url record (`< 1,000` bytes, `MAX_DISCOVERY_PACKET_BYTES = 1_000`; never tokens or secrets), signs the Pkarr packet on the phone, and pushes it to that gateway via `RpcOp::PutDiscoveryPacket`. Non-`--relay off` gateways republish their own opaque signed packet hourly without ever holding `K_backup`, vault decryption keys, or discovery signing keys; LAN-only `--relay off` gateways use the recovery QR instead. Restore probes all discovered candidates (`0..8` slots ∪ QR ∪ Directory v2) for verified heads before choosing.

A restored catalog with a pending deletion that the retention journal canceled starts in read-only recovery mode. Rebuilding removes the stale deletion hold before cleanup can run.

## 5. Snapshot & WAL ownership

- **Lock-free read pin:** `snapshot::take_at_path` opens `PinnedPages` (`SQLITE_OPEN_READ_ONLY`) directly on the vault path **without** holding `handle.vault.lock()`, runs `quick_check`, census, `user_version`, `history`, live blob discovery (`content_files`), dirty-range sealing, `blob_chunks` lookup, and Merkle tree v6 assembly (populating `parent_root` and bounded `ancestors`). Only the brief post-pin `wal_checkpoint(TRUNCATE)` acquires `vault.with_exclusive_connection`.
- **Bounded WAL folding when unpaired or offline:** Every vault connection sets `wal_autocheckpoint = 0`. Whenever the phone is unpaired or no paired gateway is reachable and `-wal` exceeds `WAL_FOLD_FRAMES` (4,096 frames, ~16 MiB), `fold_wal_if_needed` harvests `wal::dirty_ranges` into `state.db`'s persistent `dirty_range` table, runs `PRAGMA wal_checkpoint(TRUNCATE)`, and updates `disk_mark`. The next snapshot unions `dirty_range` with live WAL frames and clears `dirty_range` once recorded.
- **Periodic full read & write-behind guard:** Every 4th snapshot, at least daily, on `fresh_open`, or whenever `disk_mark` differs from the post-checkpoint mark, every range is read and `db_hash` is set.
- **Durable `blob_chunks`, checkpoints & discovery state (`CBS2`):**
  - `state.db` (`STATE_APPLICATION_ID = CBS2`, no `os_bundle` table) stores `gateway` rows with `(gateway_id, addrs, relay_url, relay_custom, label, epoch, discovery_slot, discovery_dirty, claim_owed, checked_head, checked_bytes, checked_ms, …)` (no certificate DER or pin), `pinned_checkpoint` (divergent checkpoint roots preserved from retention), and `blob_chunk(hash, class, idx, name, digest, len, profile)` for every sealed blob (populated on stream-in in `stage.rs`, on snapshot sealing, and hydrated from the gateway's standing `head` on `VAULT_KNOWN` re-pair before any snapshot runs).
  - Toggling `exclude_videos` switches video entries between `EntryKind::ExcludedOriginal` and `EntryKind::Original` using `blob_chunks` without erasing known chunk refs.
  - `Env::rebuild` checks local `Staging`, `ByteStore`, and finally peer gateways (`peer_stores`) so a newly paired second gateway repairs cloud-only ("Free up space") originals from Gateway 1.

## 6. The phone engine, restore & mobile driver

- **Lineage & divergence guard (`compare_lineage` + `pinned_checkpoint`):** checkpoint precedence is determined by `tree::compare_lineage` (`Same | FirstNewer | SecondNewer | Divergent`) rather than `(epoch, generation, writes)` alone. Divergent checkpoints are recorded in `pinned_checkpoint` so retention always includes them in the keep set and no unique edits are silently overwritten. Offline gateways during restore/takeover record `claim_owed` and have their standing head inspected and preserved before claiming on reconnect.
- **Unheld media guard:** `enter_media` adds `unheld_orig_files` (for `Originals`) or `unheld_thumb_files` (for `Thumbnails`) to `phase.skipped`, preventing `oroot`/`troot` confirmation until every in-scope file has sealed refs and every ref is confirmed on the gateway.
- **Explicit `SelectedPath` & `relay_custom`:** transport path selection is typed as `SelectedPath::{Unknown, Direct, PublicRelay, CustomRelay}` and re-evaluated between upload bundles, with `relay_custom` carried end-to-end. Over `SelectedPath::PublicRelay`, the engine still confirms records and thumbnails so the vault stays current away from home, while holding heavy originals (`WaitReason::Relayed`) until a direct P2P/LAN path (`SelectedPath::Direct`) upgrades or a custom `--relay <url>` (`SelectedPath::CustomRelay`) is used.
- **Records-first resumable batched restore:** `Restore::open` fetches only `Node::Root`, `root.range_leaves`, and an optional `root.directory` (`Restore::directory()` returns `None` if missing/unreadable without blocking records recovery), deferring `root.blobs` traversal until `Restore::entries()` / media phases run after `vault.db` opens. `Restore::records` fetches 64 ranges per batch across all provided gateways (`Store::fetch_batch`), persists verified range indices to a sibling `.restore-partial` checkpoint file beside the target path for resume across interruptions (cleaning it up on completion), and runs a post-restore bidirectional semantic check verifying every `entity` row matches its `Kind::host()` row before returning `Ok`.
- **`Check my backup` coverage & `"Free up space"` gating:** `Check my backup` samples chunks across all file sizes (including `> 8 MiB` files) plus rotated whole large originals, records `(checked_head, checked_bytes, checked_ms)` per gateway in `state.db`, and `"Free up space"` (`releasable`) is gated on verification of the current checkpoint, at most seven days old, at every fed gateway. Before OS removal both shells request a fresh read of the selected originals from the checked head. The core verifies the temporary database, membership, sizes, chunk contents and whole hashes, then checks the head again. The shells check the native resources and ask the OS for removal. A release acknowledgement identifies the content hash and the exact OS library locator.
- **Persistent `GatewayNotes`:** `collected_ms`, `held_count`, `held_purge_at_ms`, `refusal`, `damaged`, `sample_checked`, and `manifest_unreadable` live as typed columns on `gateway` in `state.db` (`CBS2`) so `retention::collect` (every 6 hours, preserving `pinned_checkpoint` roots) and status notes survive mobile process suspension/termination, and `held_count` pages through all held rows without truncating at 200.
- **Concurrent multi-gateway pass & in-process mobile execution:** Reachable gateways run upload bundles concurrently in `drive::run_pass`; `"Back up now"` loops until debt is cleared or a gateway refuses/stalls (no 8-round cliff); `bring_originals` loops batches until all due originals are fetched or the pass budget/cancellation triggers. Both shells run passes in-process over the iroh QUIC client (no `URLSession` background uploader or `os_bundles` handoff): iOS uses `beginBackgroundTask` (foreground departure), `BGContinuedProcessingTask` (iOS 26+ user-initiated `"Back up now"`), and `BGProcessingTask` / `BGAppRefreshTask` (overnight and periodic windows), while Android uses WorkManager; iOS `VaultFileProtection` applies `completeUntilFirstUserAuthentication` on top-level vault directories rather than walking every file in `vault.bytes/` on launch.

## 7. Invariants and simulation

`crates/vault/tests/backup_sim.rs` verifies truthful status (including unstreamed OS-only photos never claiming `"Backed up"`), the commit rule, never deleting needed data (including freed-up cloud-only originals across `state.db` reset + re-pair, `exclude_videos` toggles, and `pinned_checkpoint` roots), convergence (including peer-repair to a second gateway), bounded work, and vault isolation across all planted bugs.

## Incremental first setup and committed deletion

The records pass can publish before it has any media payloads. The phone keeps the attempted root per gateway across restarts and pins it during local cleanup. When a newer snapshot descends from that root, the engine first tries to finish the interrupted revision. It queries the gateway for missing objects. If the gateway already has them all, it can publish without sending payloads again. A changed overflow range must match the old digest. When that revision can no longer be reconstructed the engine can move forward to a consistent newer root.

On a connected phone, the Android and iOS library readers opt into sending chunks during discovery. This path needs one paired gateway with confirmed records, an eligible unmetered transfer and a permitted route. It groups up to two chunks of a large original for each holdings check and sends the missing chunks together. Small single-chunk resources can wait in the existing durable staging area. The next resource triggers a grouped check and upload when it would fill staging, reach 32 names or bring the group to at least 8 MiB of sealed data. The last resource can take the transfer past that threshold by up to one sealed chunk. A normal pass can send a smaller tail or retry a refusal from staging. The phone rechecks transfer rules, the destination and the permitted route before sending. A group only releases staged files the gateway reports held or acknowledges individually.

The library reader reuses its local ledger connection between resources and releases it on a drain, pause, token replacement or close. No ledger lock spans a gateway request. Records publication can reuse the stream connection while the gateway identity, epoch, token and route settings stay the same. Manual transfers, interrupted reads, discovery before pairing and unavailable routes can require another library read. The spool has a byte ceiling. Finishing the stream commits its locator and ordered chunk references together. Uploaded bytes alone do not establish recovery. A fresh phone discovers the original through records and the encrypted blobs tree after publication.

Both shells continue when a 128 MiB library page fills, even inside the final discovery page. A single larger asset can start an empty page. iOS accounts for the still, paired video and camera original together. A vanished PhotoKit boundary replays the overlap. Both readers defer retries until the end of the scan. A phone-local SQLite queue keeps one outstanding reason per native asset, including the resource role when known. Each request can carry up to 32 due IDs. Failures wait at least a minute and repeated failures back off to six hours. The next eligible library read performs the retry. A legacy cursor hands its deferred IDs to the queue before advancing. A successful merge or a confirmed removal clears the item. Limited access cannot prove removal.

When the current records are published, Backup counts complete library items separately from content hashes. It groups the source records for an asset on its originating device, including the original under an edit and the paired movie. Every original must have coverage and an outstanding discovery failure prevents a complete claim. The denominator includes known failures. An asset the OS has never exposed cannot be counted.

Device schema 6 tracks changed hashes, queued local preparation, a rotating library cursor and per-file receipts. A receipt belongs to a gateway, hash and class. Advancing the confirmed root invalidates changed or removed entries and preserves unchanged evidence. For a partially transferred original, acknowledged chunk names survive restart. The engine records each page in one transaction, promotes complete files and skips previously confirmed work at the next pass. Withdrawal clears receipts. Whole-class pointers remain available. Routine snapshots reuse the previous media tree when membership is unchanged and patch affected paths for new chunk references. Membership changes, verification, restore and retention can still require full traversals. The phone can collect against an existing published head under space pressure.

Each eligible pass spends up to 64 listing pages, tree nodes or sweep batches on collection and up to 64 tree nodes indexing the routine read-back sample. Both walks keep their frontier in device state. Collection lists candidates before tracing retained roots. It adds new roots on resumption, protects undo holds and binds each delete to the observed head. Prior marks can delay reclamation until the next collection. A refused delete leaves its page pending. The sample index belongs to one confirmed root and set of confirmed classes. A change rebuilds that index. The keyed draw and rotating name walk use indexed lookups.

An interrupted explicit check can reuse sealed downloads for the same gateway and head when space permits. The gateway must read and verify a cached object's current bytes. The phone still opens the sealed data, rebuilds the scratch database and checks file hashes. Completion, switching heads or forgetting the gateway discards cached downloads. The cache saves network bytes. Reopening records, testing holdings and verifying the sample can repeat work. Removal always reads the reviewed originals afresh.

When records restore succeeds but the media catalog cannot be read, the phone keeps the records. A subsequent eligible drain retries the verified catalog before building another snapshot, so an intervening note edit can retain the original chunk references.

`checkpoint_notes` opens retained records in scratch space and pages through notes, including trashed notes, without moving the writer. Both shells expose this under Recovery → Earlier notes. Saving a copy reopens the chosen checkpoint, retrieves and verifies attached originals, then creates a new note with its attachments in one vault transaction. The old item, other live edits and the writer role stay in place. This copies note content and attachments. It does not roll back the vault, restore arbitrary app history or recreate the old note’s relationships.

Trash eligibility follows committed references. Crossing `purge_at` alone removes no media from a snapshot. Committed purge and reference collection remove the file from subsequent manifests, while retained checkpoints continue protecting their own references. Staging chunks may be evicted after one reachable gateway holds them, with peer repair feeding additional gateways. OS-original release continues requiring every fed gateway and checkpoint-bound verification.
