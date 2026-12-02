# `crates/gateway` — the gateway, protocol 1

A Centraid gateway is a **blind store a phone backs its vault up to, directly** ([#1080](https://github.com/srikanth235/centraid/issues/1080), [#1212](https://github.com/srikanth235/centraid/issues/1212)). The phone is the vault and the only writer; the gateway is a laptop, a NAS or a small VPS that keeps sealed objects it cannot open, under names it cannot invert, and answers a handful of framed RPC operations over `iroh 1.5.0` QUIC. This crate is the whole of it: the protocol's rules, the gateway a member runs, and the client a phone links.

| Module | Feature | What it is |
| --- | --- | --- |
| `rules` | always | The protocol as pure functions over a `State` trait: no clock, no file, no socket, no randomness — time and fresh tokens are arguments. The wire types, the refusal codes, the claim preimage, the bundle framing, the pairing payload (`v: 3`), short pairing codes (`CP1`), per-gateway blind discovery slots (`CD2`), and the conformance suite. |
| `client` | `client` | The phone's `iroh 1.5.0` QUIC + Pkarr client: every RPC op as a method, explicit `SelectedPath` + `relay_custom` tracking, plus short-code and `CD2` discovery slot resolution. |
| `server` | `server` (implies `client`) | The gateway: the Ed25519 identity (`endpoint.key`), SQLite state + signed `state.journal`, read-only recovery mode + `rebuild-catalog`, append-only packfiles, the QUIC RPC handlers (`rpc.rs`), the sweeps, Bonjour/mDNS, Pkarr short-code & blind `CD2` packet republishing, the CLI's pieces, and a test harness any crate can spawn. |

The default is both features, so the workspace gate runs the suite over the wire. A phone depends on `centraid-gateway = { default-features = false, features = ["client"] }` and links no listener or SQLite.

## The protocol

**`iroh 1.5.0` QUIC** (`ALPN = "centraid-backup/1"`), straight from the phone to the gateway over direct UDP/QUIC when reachable, or through an iroh relay (public default or member-configured `--relay <url>`) for NAT traversal and hole punching; `--relay off` restricts to LAN direct only. The gateway's long-lived identity is a 32-byte Ed25519 key (`endpoint.key`, mode `0600`) minted at the first `serve`: its 32-byte public key IS both its iroh `EndpointId` and its protocol `GatewayId` (64 lowercase hex), authenticated directly by iroh's TLS 1.3 handshake with no X.509 certificate or separate pin.

Each RPC runs on one bidirectional QUIC stream:

- **Request:** `u32be(header_len) ‖ json(RpcRequest { op, token? })` (+ raw `rules::bundle` binary frames for `RpcOp::Bundle`).
- **Response:** `u32be(header_len) ‖ json(RpcResponse)` (+ raw object bytes for `RpcResponse::Object`, or `rules::bundle` binary frames for `RpcResponse::FetchStream`).

| `RpcOp` | Auth | What |
| --- | --- | --- |
| `Info` | none | `{gateway_id, protocol: 1, time_ms, label?}` |
| `Nonce` | none | `{nonce: 80 hex, ttl_ms: 300000}`: a single-use nonce for one pair request. **It writes nothing**: the nonce is 16 random bytes, 8 bytes of issue time and a 16-byte MAC over them and the gateway id, keyed by `nonce.key`, so ten thousand unauthenticated calls leave the database as it was. Names no vault. At 4096 _spent_ nonces still inside their five minutes: `BUSY` |
| `Pair` | none | `{vault_id, label, kind, nonce, token_hash, secret? \| claim? \| read?}` → `{token_hash, epoch, gateway_id}` (client generates the 32-byte bearer token, persists it in Keychain before sending, and binds `token_hash` into the signed preimage; exact retry returns current status — see [Pairing, short codes & blind discovery slots](#pairing-short-codes--blind-discovery-slots)) |
| `Head` | bearer | the head **as the phone signed it**: `{name, prev, taken_at_ms, epoch, generation, writes, set_at_ms, signature, claim}`, or `NO_HEAD` carrying the writer epoch and the `claim`. `epoch` is what the phone signed; `claim` is the vault's standing claim (`{epoch, head_seen, nonce, signature}`, null before any claim), the same shape `MOVED` carries: the phone takes the writer epoch as the greater of the verified head's and the verified claim's epoch, and acts on no unsigned number |
| `SetHead` | bearer, write | `{name, prev, taken_at_ms, generation, writes, signature}`: the vault key's signature over the head ([`signing`](src/rules/signing.rs)). Judged in order: signature, clock (`CLOCK_AHEAD`), generation (`OUT_OF_ORDER`), writes (`OUT_OF_ORDER`), compare-and-set on `prev` (`HEAD_CONFLICT`), manifest held (`NOT_FOUND`). The same head with the same signature answers itself again |
| `Snapshots` | bearer | `(after?, limit)` → `[{name, taken_at_ms, registered_at_ms, held_at_ms?, purge_after_ms?}]` by name, at most 1000 a page; a snapshot whose manifest is held for deletion stays listed, with its dates |
| `Exists` | bearer | `{names}` (at most 1000) → `{missing}`: the names not live (absent, held for deletion, or damaged) |
| `GetObject` / `HeadObject` | bearer | the bytes, or one byte range of them; a whole answer and `HeadObject` carry the size and digest. A held object is still served. Objects arrive only through `Bundle` |
| `Bundle` | bearer, write | **the one upload.** A streamed body of frames `name (32) ‖ digest (32) ‖ u32be len ‖ object`, all raw, at most 256 MiB → `{results: [...]}`, one result per frame in the order sent: `stored`, `there` (same digest, live), `held` (same digest under a hold: the hold is lifted and the slice kept), `taken {digest, state: live\|held\|damaged}` (the name is not free under another digest: **not an acknowledgement**), `full` (the disk refused it), `too_large` (over `MAX_OBJECT_BYTES`: read past, not stored), or `refused {code}` (`DIGEST_MISMATCH`: truncated out of the staged packfile). **Frames stream sequentially into a staged packfile, `fsync` once at stream end (or disconnect), and commit together in one SQLite transaction**; any truncated trailing frame is truncated before promotion |
| `Fetch` | bearer | `{names}` → the held-or-live objects in the same framing, in the order asked |
| `Objects` | bearer | `(after?, limit)` → `[{name, size, digest, stored_at_ms}]` of what is live, sorted by name, at most 1000 a page |
| `Held` | bearer | `(after?, limit)` → `[{name, size, digest, kind: "object" \| "snapshot", held_at_ms, purge_after_ms}]` by name: what the vault key asked to delete and the gateway is holding for seven days |
| `Delete` | bearer, write | `{names, generation, head_root, signature}` → `{deleted, freed, refused}`. **Signed by the vault key, bound to the head it was computed under**: the preimage is `… ‖ u64be(generation) ‖ head_root ‖ names_digest` (`head_root` empty for a vault with no head), and the gateway takes it only while `head_root` is its current head and `generation` is next in order, else `HEAD_CONFLICT` carrying the head it has, so a delete a phone computed from a head a rolled-back gateway never had holds nothing. Nothing is removed: each name is held for seven days by the gateway's clock. The head's manifest is refused `HEAD_IN_USE` |
| `Undo` | bearer, write | `{names \| null, generation, signature}` → `{undone}`: lifts the holds of the names, or every hold when null. Signed; never moves the head |
| `Check` | bearer, write | `{name, generation, signature}` → `{state: intact\|damaged\|missing}` (decision 34): the gateway hashes that one stored object against its recorded digest; a mismatch (or a file gone) marks the name damaged so a signed delete frees it at once, a match changes nothing. Signed under its own context (`centraid-gateway-check-v1`) over gateway, vault, epoch, generation and the name, ordered by the same counter as a delete (a replay is `OUT_OF_ORDER`, a token alone `UNAUTHORIZED`, a frozen vault `FROZEN`); at most 64 names per vault per hour, then `BUSY` |
| `PutDiscoveryPacket` | bearer, write | stores an opaque phone-signed `CD2` Pkarr discovery packet (`<= MAX_DISCOVERY_PACKET_BYTES = 1_000` bytes) for this vault so non-`--relay off` gateways republish it hourly without holding `k_backup` or discovery signing keys |
| `Revoke` | bearer | `{revoked: true}`: the calling token is forgotten and is `UNAUTHORIZED` on every op after, with **no tombstone**; any token of the vault may revoke itself |

**Auth.** `RpcRequest.token`: 32 random bytes in hex, generated on the phone and persisted in Keychain before `Pair`; the gateway receives and stores only `token_hash = blake3(token)` and returns `token_hash` in `Paired` (never the raw bearer token). The vault in the op must be the token's. A stranger, a token for another vault and an unknown vault get the same `UNAUTHORIZED`, so none is an oracle. **A takeover leaves no live older token**: a claim deletes every token of the vault, reads included, and leaves a tombstone (the token's hash, its vault and epoch) for a year, at most 64 a vault; a revoked token answers `MOVED` carrying the signed claim on **every** op, reads included, until its tombstone is pruned, and `UNAUTHORIZED` after. A read grant never writes and a write by one is `UNAUTHORIZED`. A write to a vault the operator froze is `FROZEN`.

**One counter.** Heads, deletes and undos share a `generation` per vault. A signed record is accepted only if its signature verifies, its `generation` is above the standing one by at most 256 (else `OUT_OF_ORDER`, carrying the standing epoch, generation and writes), and, for a head, its `writes` has not fallen. A claim resets the counters; the first record of the new epoch is at generation 1 to 256.

**Refusals.** Every refusal is `RpcResponse::Refused { status, body: {"code", "time_ms", ...companions} }`. A code is never a sentence, and each has exactly one status; the client treats a refusal under any other status as a broken answer.

| Code | Status | Companions | When |
| --- | --- | --- | --- |
| `BAD_REQUEST` | 400 |  | a malformed body, name or parameter |
| `DIGEST_MISMATCH` | 400 | `digest` (what the bytes hash to) | the bytes are not the declared digest (a bundle frame answers it as `refused`) |
| `CLOCK_AHEAD` | 400 | `skew_ms` | a head dated more than 300,000 ms ahead of the gateway's clock |
| `UNAUTHORIZED` | 401 |  | no token or the wrong one; a bad, missing or replayed signature; a spent, expired or unknown nonce or pairing secret |
| `NOT_FOUND` | 404 | `name` | no such object; a head naming a manifest not live |
| `NO_HEAD` | 404 | `epoch` | the vault has no head yet |
| `MOVED` | 409 | `epoch`, `claim: {epoch, head_seen, nonce, signature}` | another phone has taken over: a token a claim revoked. The phone verifies the claim against its own vault key |
| `VAULT_KNOWN` | 409 |  | a pairing secret offered for a vault already here |
| `EPOCH_CONFLICT` | 409 | `epoch`, `head` | a claim whose epoch is not the writer epoch plus one |
| `HEAD_CONFLICT` | 409 | `epoch`, `head` | a compare-and-set that lost, a claim's `head_seen` that is not the head, or a delete whose `head_root` is not the head |
| `OUT_OF_ORDER` | 409 | `epoch`, `generation`, `writes` | a signed record not newer than the standing one, or more than 256 ahead, or whose writes fell |
| `NAME_TAKEN` | 409 | `digest` (the one held), `state`: `live` \| `held` \| `damaged` (additive; absent reads as live) | the name is held under another digest. A bundle frame answers it as `taken`, with the same companions |
| `HEAD_IN_USE` | 409 | `name` | deleting the head's manifest |
| `TOO_LARGE` | 413 | `limit` | an object over 4 MiB + 52 bytes (`4,194,356`, `CSB4`; a bundle frame answers it as `too_large`), a discovery packet over 1,000 bytes, or a bundle over 256 MiB |
| `TOO_MANY` | 413 | `limit` | more than 1000 names |
| `BAD_RANGE` | 416 | `size` | a byte range the object cannot satisfy |
| `FROZEN` | 423 | `since_ms` | the operator froze the vault (or the gateway is in read-only recovery mode): state-changing ops are refused; reads, `Nonce` and `PairKind::Read` answer |
| `INTERNAL` | 500 |  | the gateway's store failed; **not a refusal**, the phone retries |
| `BUSY` | 503 | `retry_after_ms` | 4096 live nonces, or more than 64 checks an hour; ask again later (the client waits the `retry_after_ms` and asks again) |
| `DISK_FULL` | 507 |  | the gateway's disk refused the write (a bundle frame answers it as `full`) |

### Pairing, short codes & blind discovery slots

`centraid-gateway pair` prints a `PairPayload` v3 as JSON and as a terminal QR (`{"v":3,"gw":"<64 hex>","relay"?,"addrs":[...],"secret":"<32 hex>","exp_ms":<int>,"label"?}`) alongside an **8-character Crockford Base32 short pairing code** (`XXXX-XXXX`). The 40-bit short code deterministically derives a single-use Pkarr rendezvous Ed25519 keypair and an XChaCha20-Poly1305 key/nonce sealing the `PairPayload` in a `"CP1"` envelope, published over encrypted Pkarr with LAN mDNS fallback (`rules::short_code`, `client::pkarr`).

The pairing secret is 16 random bytes, good for one new vault, once, for a day; the gateway keeps only its BLAKE3, and at most 64 unused ones are live (minting another drops the oldest; a used or expired one is pruned a week later). The phone generates its 32-byte bearer `Token`, persists it in Keychain first, parses the payload (`rules::payload::PairPayload::parse`) or resolves the short code, dials the gateway authenticating its `EndpointId`, asks `RpcOp::Nonce` for a single-use nonce, and pairs with one of three kinds binding `token_hash = blake3(token)`. **Every kind signs the nonce and `token_hash`, and a request whose signature verifies spends the nonce**, so a recorded request cannot be replayed. An exact retry returns current status (`Paired` if active without bumping `writer_epoch`, `Moved` with standing claim if superseded, `Unauthorized` if revoked). A nonce is judged first (MAC, gateway, age), then the signature, and only a valid signature writes the nonce's id to the spent table: a forged, expired, foreign or wrong-key request writes nothing and leaves the nonce unspent:

- **`secret`** admits a vault this gateway has never seen, at writer epoch 1, **to a phone that holds the vault key**: `{secret, signature}` where the signature is over `"centraid-gateway-pair-v1" ‖ gateway_id ‖ vault_id ‖ blake3(secret) ‖ nonce ‖ token_hash`. The nonce, then the secret, then the signature are checked, and any failure is `UNAUTHORIZED` and spends neither the secret nor the nonce. A known vault is refused `VAULT_KNOWN` (`FROZEN` if frozen) and the secret is not spent. **What this stops and what it does not:** someone with the QR cannot squat the member's vault id on this gateway. A photographer who pairs _their own_ vault with the secret first still spends the member's code; the member sees `UNAUTHORIZED`, prints another code, and the console printed the stranger's safety number as it landed (decision 25: accepted).
- **`claim`** is a restore or a takeover by a phone holding the vault identity key. It signs, with Ed25519, `"centraid-gateway-claim-v1" ‖ gateway_id ‖ vault_id ‖ u64be(epoch) ‖ head_seen ‖ nonce ‖ token_hash` (`rules::signing::claim_preimage`, which the phone calls too). `epoch` must be the writer epoch plus one and `head_seen` the current head, or nothing moves. In one step the gateway deletes **every** older token (reads included) leaving tombstones, lifts every held delete, stores the claim to be carried by `MOVED`, and resets the generation and writes. There is no delay on a takeover.
- **`read`** is the same signature at epoch 0: a token that reads and never writes, so a restoring phone can read the head before it claims (and remains available in read-only recovery mode).

**Per-gateway blind Pkarr discovery slots (`CD2`, `rules::discovery`, `MAX_DISCOVERY_SLOTS = 8`):** from a vault's `K_backup` (derived solely from the 24 words), the phone derives `8` independent Pkarr keypairs and encryption keys (slots `0..8`), encodes each gateway's compact binary + base64url record (`< 1,000` bytes, `MAX_DISCOVERY_PACKET_BYTES = 1_000`; never tokens or secrets), signs the packet on the phone, and pushes it to that gateway via `RpcOp::PutDiscoveryPacket`. Non-`--relay off` gateways republish their own opaque signed packet hourly without ever holding `K_backup`, vault decryption keys, or discovery signing keys; LAN-only `--relay off` gateways use the recovery QR. Restore probes all discovered candidates (`0..8` slots ∪ QR ∪ Directory v2) for verified heads before choosing.

Every record the vault key signs — claim, read grant, head, delete, undo, pairing — has its own context string and is built in one module, [`rules::signing`](src/rules/signing.rs); the known-answer vectors are [`contracts/crypto/gateway-signing-vectors.json`](../../contracts/crypto/gateway-signing-vectors.json).

When a pairing lands, `serve` prints the pairing **safety number** — `centraid_identity::safety_number_of_bytes` over the vault identity key and the gateway's 32-byte `EndpointId`, the digits the phone shows — and `pairings` prints it beside each vault. Nothing about it is on the wire.

### What a phone's store relies on

The `store/` cases of the suite hold these, and the vault's `MemoryStore` models them in memory ([#1080](https://github.com/srikanth235/centraid/issues/1080), the root's ruling A15):

- **Write-once by name and digest.** A live name with the same digest is `there` and nothing moves. A name under another digest is `taken`, carrying the digest the gateway holds and the name's state, and **it is not an acknowledgement**: sealing is deterministic, so another digest under a name means the gateway is wrong or the name is damaged. `BundleAnswer::acknowledged` is `stored` + `there` + `held`, and `BundleAnswer::taken` lists the `taken` frames for the phone to compare digests.
- **A held delete is not live.** `Exists` lists it missing — which is what leads the phone to send it again — the live listing leaves it out, `Held` lists it, and a frame with the recorded digest lifts the hold (`held`), so the purge leaves it alone (a file that still verifies is kept as it is; a damaged one is replaced by the same bytes, which is how a damaged copy heals without waiting out the week). A frame of the same name under another digest is `taken`. **A signed delete frees a damaged name:** a delete naming an object the gateway marked damaged removes its row and file at once (no hold; an undo restores nothing), answers it in `freed` apart from `deleted`, and a re-sealed frame is then a first write. A token alone cannot (`UNAUTHORIZED`), a frozen vault refuses, the head's manifest is `HEAD_IN_USE`, and a damaged manifest a snapshot row still names is held as any other. Until the purge, `GetObject` and `Fetch` still serve its bytes: a restore that began from a snapshot keeps reading it while retention drops that snapshot.
- **Deleting is idempotent.** A name never stored, already held or already purged is `deleted`; a name already held keeps its date.
- **A head names a live manifest**, never one absent, held or damaged.
- **A damaged object is not served.** The scrub marks what no longer hashes to its digest; `Exists` lists it missing so the phone sends it again, `GetObject` answers `NOT_FOUND`, and `Fetch` leaves it out. A name whose slice is gone from its packfile is marked the same way the moment an `Exists` or a bundle frame meets it, without waiting for the scrub, so the frame that brings it back stores it.

### Bodies stream at both ends

A backup is thousands of sealed chunks (at most 4 MiB and 52 bytes each, `CSB4`) sent through `Bundle` and restored through `Fetch`, in bodies of up to 256 MiB (the root's ruling A14). The gateway streams arriving frames into a staged packfile while hashing each frame, `fsync`s once, promotes the packfile and commits all completed frames in one SQLite transaction, and serves `Fetch` and `GetObject` via positioned slice reads (`pread`). The client sends `bundle_parts` from memory or straight from staged files and hands a `fetch_each` answer over one verified frame at a time. `tests/store_client.rs` sends 252 MiB up and back while the process grows by a few MiB.

## The data directory

Everything a gateway has is one directory of plain files. Copying it anywhere copies the gateway.

| Path | What |
| --- | --- |
| `endpoint.key` | the gateway's 32-byte Ed25519 secret key, minted at the first `serve`, mode 0600; its public key is `EndpointId` / `GatewayId` |
| `nonce.key` | 32 random bytes that key the nonce MAC, minted after the state is accepted and before any socket is bound, mode 0600. A lost key only makes the nonces in flight fail |
| `state.db` (and its `-wal`, `-shm`) | SQLite: vaults, BLAKE3 of tokens and pairing secrets, normalized `head(vault, name, set_at_ms)` joining `snapshot`, snapshot history, opaque `CD2` discovery packets, and the object index (`pack_id`, `pack_offset`). `application_id` `CGW4`, `user_version` = the number of ladder rungs (`src/server/sql/ladder/`). An older gateway's folder, or another program's file, is refused with the sentence below, exit code 2, the file untouched; a newer rung is refused too. If missing or corrupt, the gateway enters read-only recovery mode (`is_recovery_mode`) until `rebuild-catalog` rebuilds `catalog.db` |
| `state.journal` | signed append-only journal mirroring every accepted `Head`, `Claim`, `Hold`, and `Unhold` transition for catalog reconstruction |
| `packs/<vault>/<pack>.pack` | append-only sealed object packfiles |
| `staging/` | packfiles being staged or compacted; emptied when `serve` starts |
| `serve.json` | the bound address, `--relay`, `--name` and `--announce` addresses `serve` last recorded, which `pair` and `health` read |
| `sweeps.json` | when the purge and the scrub last finished |
| `logs/` | macOS only: the launchd agent's output |

**What a stolen copy yields.** Ciphertext; object names, which are keyed hashes nobody can invert; digests of the ciphertext; sizes; times — paired, stored, held for deletion, heads set, snapshots taken; device labels; the vault identity **public** keys, writer epochs and the **signatures** the vault key made (heads, the last claim, `state.journal`); opaque `CD2` discovery packets; the BLAKE3 of revoked tokens. No nonce row names a vault. No plaintext, no plaintext hash and no key that opens anything (nor `k_backup` or discovery signing keys) has a column or a file to arrive in, and the suite's canary scans every byte of the directory, file names included, for each. Tokens and pairing secrets are there only as BLAKE3 of 32 and 16 random bytes, so none can be replayed. The directory does hold **the gateway's `endpoint.key`**: a thief who can also answer for that `EndpointId` can impersonate it to its phones — and receive more ciphertext, or lose what they send. After a theft, mint a new identity (move `endpoint.key` and `nonce.key` aside and `serve`) and pair each phone again.

**An older data folder.** `serve` and `pairings` print "This data folder was made by an earlier version of the gateway, and this version cannot open it. Nothing was changed. Move the folder aside and start again; every phone will need to pair again." and exit with code 2. A phone whose gateway answers below protocol 1 gets `GatewayTooOld` and the member is told to update the gateway; there is no fallback to another protocol.

## The sweeps

- **Purge, discovery & compaction, hourly**: every held delete past its seven days loses its row (a frozen vault's are skipped), sparse packfiles (≥ 50% dead bytes) and multiple small packfiles (< 16 MiB) are compacted into dense packfiles up to 256 MiB, expired nonces/pairing secrets/revoked-token tombstones are pruned, opaque phone-signed `CD2` discovery packets are republished to Pkarr (when `--relay` is not `off`), and **orphan** staging and `.pack` files older than an hour with zero referencing rows are removed. Destructive sweeps pause while the gateway is in read-only recovery mode (`is_recovery_mode`). **A hold counts only the time the gateway watched.** If more than three sweep intervals (three hours) passed since the last sweep, the whole gap is added to every hold's due time, in the same transaction and before anything is purged, so a gateway that slept for a month, or whose clock jumped a year, never ends a hold early, and a hold keeps all the time it had left. A clock that goes backwards purges nothing and shortens nothing.
- **Scrub, quarterly**, and on demand with the `scrub` verb: walks `object_by_pack` in `(vault, pack_id, pack_offset)` order, opening each packfile once and hashing every object slice sequentially against its digest — no key involved — and what fails is marked damaged.

Each is due one interval after it last finished, by the gateway's clock, as `sweeps.json` records: a restart or a night asleep does not reset the quarter, a gateway off for a month sweeps once when it wakes, and a failed sweep is tried again an hour later. Both log counts only, never a name. Every listing a sweep or a route runs is a seek by key, never an offset (`tests/plans.rs`).

## The CLI

```text
centraid-gateway serve           --data-dir DIR [--bind 0.0.0.0:8443] [--relay <default|url|off>] [--name NAME] [--announce HOST:PORT]... [--no-mdns]
centraid-gateway pair            --data-dir DIR [--port 8443] [--relay <default|url|off>] [--name NAME] [--announce HOST:PORT]...
centraid-gateway pairings        --data-dir DIR [revoke <token id>]
centraid-gateway vault           <id8> freeze|unfreeze|undo|purge-now [--yes]|delete-vault [--yes] --data-dir DIR
centraid-gateway scrub           --data-dir DIR
centraid-gateway rebuild-catalog --data-dir DIR
centraid-gateway health          [--data-dir DIR] [--addr HOST:PORT] [--gateway-id HEX] [--relay <url|off>]
centraid-gateway install         --data-dir DIR [--bind 0.0.0.0:8443] [--relay <default|url|off>] [--name NAME] [--announce HOST:PORT]... [--dry-run] [--label dev.centraid.gateway]
```

`--data-dir`, `--bind`, `--relay`, `--name` and `--announce` also read `CENTRAID_GATEWAY_DATA_DIR`, `CENTRAID_GATEWAY_BIND`, `CENTRAID_GATEWAY_RELAY`, `CENTRAID_GATEWAY_NAME` and `CENTRAID_GATEWAY_ANNOUNCE`.

- **`serve`** runs with no vault. On an empty directory it mints `endpoint.key`, binds the iroh QUIC endpoint (`--relay default` for public relay + Pkarr, `--relay <https://...>` for a custom relay, or `--relay off` for LAN direct only), persists its bound address, relay, name and announced addresses in `serve.json`, and prints the `GatewayId` (`EndpointId`), name, relay mode, first `PairPayload` v3 QR and 8-character short code (`XXXX-XXXX`); nothing is stored until a phone pairs. If the catalog database is missing or corrupt, `serve` enters read-only recovery mode (`is_recovery_mode`), refusing mutations and pausing destructive sweeps while still serving reads and `PairKind::Read` grants. It advertises `_centraid-gateway._tcp` on the LAN (TXT `gw`, `v=1`, `label`) unless told `--no-mdns`, runs the sweeps, and stops on Ctrl-C or `SIGTERM`.
- **`pair`** prints a fresh `PairPayload` v3 QR and 8-character short code (`XXXX-XXXX`, published via encrypted Pkarr) beside a running `serve`, inheriting the persisted port, `--relay`, `--name` and `--announce` entries unless overridden. Address discovery ranks RFC1918 LAN (`192.168.0.0/16`, `10.0.0.0/8`) and Tailscale CGNAT (`100.64.0.0/10`) ahead of `172.16.0.0/12` Docker bridges.
- **`pairings`** lists each vault: its writer epoch, safety number, head and tokens — each with its id, the first 12 hex characters of its BLAKE3 — and how many pairing secrets wait, were spent or expired. **`pairings revoke <token id>`** forgets one token, for a phone that is lost and cannot revoke itself.
- **`vault <id8> <verb>`** is the member's last word over one vault, `id8` the first 8 hex that `pairings` prints (refused when it names more than one). Local and unsigned, through the same rules a phone's request goes through; each prints counts, never a name; a refusal exits 3. **`freeze`** refuses every state-changing op (`FROZEN`) and skips the vault in the purge; reads, nonces and read grants still answer. **`unfreeze`** lifts it and adds the time it lasted to every hold, so freezing does not burn the week. **`undo`** lifts every hold, no signature, frozen or not. **`purge-now --yes`** makes every hold of an unfrozen vault due and runs the purge once. **`delete-vault --yes`** removes a **frozen** vault: tokens, tombstones, head, snapshots, claim, then every object in pages by name; not held.
- **`scrub`** runs the scrub now.
- **`rebuild-catalog`** reconstructs `catalog.db` from `packs/` and `state.journal` to exit read-only recovery mode.
- **`health`** asks a running gateway for `RpcOp::Info`, authenticating its `EndpointId` from `endpoint.key` in `--data-dir` (or `--gateway-id` / `--addr` / `--relay`). It exits non-zero when the gateway is down or fails `EndpointId` authentication.
- **`install`** writes a **user** systemd unit or a launchd agent and never enables it; `--dry-run` prints it and touches nothing. The systemd unit hides the home directory and binds back only the data directory and the binary, so a data directory under `~` works; `install` creates a missing data directory, mode 0700, first.

The container image is [`deploy/gateway/Dockerfile`](../../deploy/gateway/Dockerfile); run it with `--network host`, so the QR names direct LAN addresses a phone can dial and Bonjour reaches the LAN.

## For the crates that talk to a gateway

- **`client::Client`**: `first_contact(gateway_id, relay_url, addrs)` from a scanned `PairPayload` v3 or resolved short code, then `pair`, then `destination()` — the `GatewayId`, optional `relay_url`, `relay_custom`, direct `addrs` and the token — and `Client::new(&destination)` for every later contact. **Direct UDP/QUIC with automatic relay fallback (`ALPN = centraid-backup/1`)**, reporting explicit `SelectedPath::{Unknown, Direct, PublicRelay, CustomRelay}` (re-evaluated between upload bundles) so the phone engine can hold heavy originals on `SelectedPath::PublicRelay` (`WaitReason::Relayed`) while allowing `SelectedPath::Direct` and `SelectedPath::CustomRelay`. **Idempotent calls** (`info`, `head`, `snapshots`, `held`, `exists`, `bundle`, `fetch`, `get`, `head_object`, `objects`) are repeated at most `MAX_RETRIES` (3) times when the connection dropped under them, and when the gateway answered `BUSY` the client waits its `retry_after_ms` (up to `Limits::busy_cap`) and asks again, as one of those three; the head's compare-and-set, a delete, an undo, a check and a revoke are sent once. **`Reach`** is the typed outcome — `ok`, `unreachable`, `untrusted`, `too_old`, `pair_again`, `moved`, `frozen`, `busy` — from `ClientError::reach()` or `Client::reach(vault)`. `Unreachable` is a gateway not reachable over direct or relay, `Untrusted` is a peer failing `EndpointId` authentication, and `Damaged` is bytes that do not hash to the digest they came with. Once connected every wait is bounded (`IDLE_TIMEOUT`, progress on an upload counts), and a stop given with `set_stop` is looked at every `Limits::poll` while a call waits, ending it with an interrupted `Io` error. `sibling()` gives a second client its own token over the same connection, which a restore's scan uses to handshake once. The client never says something is backed up; it returns what the gateway acknowledged.
- **`server::harness::spawn(dir)`**, behind the `test-harness` cargo feature (off by default; `cargo xtask rules` fails if anything but a dev-dependency turns it on, so the release gateway cannot link it), starts a real iroh QUIC gateway on `127.0.0.1:0` on the caller's tokio runtime, for tests in any crate: mint a pairing secret, `PairPayload` v3, or short code, get a client, move the gateway's clock (it is the test's: it starts at the wall clock and moves only when told, so every edge is exact), run a sweep now, flip a stored bit, and cut the `Cable` every stream runs through — at once, after a budget of bytes either way, or `stall()` it so connections stay open and silent (a sleeping laptop) — to take the gateway away part-way through a pass or a restore. `spawn_on(dir, addr)` starts it again where it was, and `spawn_relayed(dir, relay_url)` binds a relay-only gateway for testing `SelectedPath::PublicRelay` / `SelectedPath::CustomRelay`.
- **`rules::conformance::run(&mut target)`** is the suite every gateway must pass: named cases over a `Target`, run in memory by `tests/conformance.rs` and over the wire through the real client by `tests/conformance_wire.rs`. Each attacker test of `contracts/backup/tests.md` is a `#[test]` of the same name in both files, running its case (`conformance::NAMED`). The canary cases scan everything at rest for planted plaintexts, their BLAKE3, the keys that would open them, every token and every pairing secret.

## The tests

| File | What it holds |
| --- | --- |
| `tests/conformance.rs` | the suite over the in-memory rules, and that the suite catches a careless target |
| `tests/conformance_wire.rs` | the suite over the real gateway through the real client |
| `tests/pure_rules.rs` | that `rules` reaches for no clock, file, socket, runtime or randomness, in a path, a `use` group or an alias (the scan has its own red and green fixtures) |
| `tests/tls.rs` | iroh mutual-TLS `EndpointId` authentication (`endpoint.key` mode 0600, wrong `EndpointId` refused as `Untrusted`), short pairing codes (`CP1`), and per-gateway blind discovery slots (`CD2`) |
| `tests/transport.rs` | direct UDP/QUIC and relayed QUIC via a real local `iroh-relay`; connection reuse; retries bounded by count for idempotent calls; `BUSY` waited and counted; typed `Reach`; `SelectedPath::{Direct, PublicRelay, CustomRelay}` |
| `tests/frames.rs` | `full`, `too_large` and a digest mismatch answered per frame |
| `tests/delete_rollback.rs` | a delete computed under a newer head is refused after the data directory is put back to an older one |
| `tests/pair_from_payload.rs` | a phone pairing from the text of a QR (`PairPayload` v3) or short code; the safety line printed when a pairing lands |
| `tests/store_client.rs` | a frame's answers and which are acknowledgements; a frame committed while the body is still open; a body cut inside a frame leaving the frames before it committed; a quarter-gibibyte up and back in a few MiB |
| `tests/revoke.rs` | a phone revoking its own token, and the operator revoking a lost phone's by the id `pairings` prints: the token's bundle and `GetObject` are refused `UNAUTHORIZED` after, with no tombstone |
| `tests/data_dir.rs` | an earlier gateway's folder refused with the sentence and exit code 2, its bytes unchanged; a newer rung refused; a new folder founded at `CGW4` rung 1; raw SQL `CHECK` constraints on `object` |
| `tests/operator.rs` | `purge-now` needs `--yes` and an unfrozen vault; `delete-vault` needs a frozen one and removes everything including `packs/<vault>/`; `rebuild-catalog` and recovery mode; the binary's exit codes |
| `tests/plans.rs` | every listing seeks an index, and the test sees a planted scan, sort and offset |
| `tests/bundle_commit.rs` | one SQLite transaction per bundle; a child process killed with `SIGKILL` between pack rename and SQLite commit leaves zero rows and one unindexed `.pack` file, and the reopened gateway starts in read-only recovery mode with the sweep off until `rebuild-catalog`; a sweep during an open bundle commit removes nothing; orphan sweep concurrency safety |
| `tests/pack_compaction.rs` | sparse packfile compaction after `purge` (≥ 50% dead bytes) and small-pack coalescing (< 16 MiB) preserve every byte and digest across `GetObject`, ranged `GetObject`, `Fetch`, and `scrub` |
| `tests/head_state.rs` | `Client::head_state` verifies the head and the standing claim against the vault key and the paired gateway id before it hands out an epoch: a stub that lies in each field, and the wrong gateway or vault, is `Unverified` |
| `tests/older_gateway.rs` | a stub playing a gateway below protocol 1: the real client returns `GatewayTooOld` |
| `tests/signing_vectors.rs` | the vectors in `contracts/crypto/gateway-signing-vectors.json` (the delete vector carries `head_root`, pair/claim vectors bind `token_hash`) |
