# The gateway

[`crates/gateway`](../../../crates/gateway/README.md) is the protocol's rules, the gateway a member runs and the client a phone links. Its README holds the routes, refusal codes, CLI and data directory. This page is what to keep true when you change it. What a member is told about it: [product.md](./product.md). Check the [gateway and retention contract](../../../contracts/backup/spec.md#6-gateway-cgw5-retention-gc-check-and-honest-status) before changing the wire.

At startup the gateway reconciles physical packs and the recovery journal with the SQLite catalog. A missing vault, an unindexed pack with unique contents, or a journal ahead of the catalog disables cleanup. The operator can run `centraid-gateway rebuild-catalog` to verify physical object digests and restore signed heads. A fully duplicated pack is eligible for collection only after the indexed copy has been read and verified.

[V0 pairs one vault with one gateway](product.md#recovery-and-custody) ([#1243](https://github.com/srikanth235/centraid/issues/1243)). The [phone ledger](../../../crates/vault/src/backup/state_ladder/001_founding.sql) enforces a single pairing with `gateway_singleton`. Multiple network addresses can reach the same gateway.

## What it stores

- One data directory of plain files. Copying it copies the gateway.
- `state.db` (SQLite, `synchronous = FULL`, `application_id` `CGW5`, a `user_version` ladder) holds vault ids (public keys), writer epochs, BLAKE3 of tokens and pairing secrets, device labels, the normalized `head` table `(vault, name, set_at_ms)` joining `snapshot`, one signed row per snapshot, the last signed claim, revoked-token tombstones, single-use nonces, opaque phone-signed `CD2` discovery packets (`MAX_DISCOVERY_PACKET_BYTES = 1_000`) for hourly Pkarr republishing, and per object a name, digest of the ciphertext, size, `created_at_ms`, `(pack_id, pack_pos)` (indexed by `object_by_pack`), and times.
- `state.journal` mirrors every accepted `Head`, `Claim`, `Hold`, and `Unhold` transition as signed records alongside the packfiles so the catalog can be reconstructed after SQLite corruption or loss.
- `packs/<vault>/<pack_id>.pack` holds append-only packfiles of sealed objects. Each `RpcOp::Bundle` streams frames over a bidirectional QUIC stream into a staged packfile in `staging/<pack_id>.pack` (truncating any `DIGEST_MISMATCH` frame back to its start and any trailing partial frame on EOF or mid-stream disconnect via a detached bundle worker), `fsync`s once, atomically renames into `packs/<vault>/`, and commits all completed valid frames in one `BEGIN IMMEDIATE … COMMIT` SQLite transaction. `GetObject` and `Fetch` serve byte slices directly via positioned reads (`pread` / `seek_read`).
- Identity is `endpoint.key` (32-byte Ed25519 secret key, mode `0600`), minted at the first `serve`. Its 32-byte public key IS both the iroh `EndpointId` and the protocol `GatewayId` (64 lowercase hex), authenticated directly by iroh's TLS 1.3 handshake (`ALPN = centraid-backup/1`) with no X.509 certificate or separate pin.
- Every phone-facing decision is in `src/rules`, with no clock, file, socket or randomness. `src/server` adapts it (SQLite, files, iroh QUIC RPC in `src/server/rpc.rs` and `serve.rs`, Pkarr/mDNS, sweeps) and decides nothing. [pure_rules tests](../../../crates/gateway/tests/suite/pure_rules.rs) scans the rules for any reach.

## What it must never be able to do

- Decrypt an object, recognise a known file, or hold a member key (`k_backup`, vault decryption keys, or Pkarr discovery signing keys). Object names are keyed hashes it cannot invert. The crate has no sealed-format code and depends on no `centraid-media`.
- Hold member plaintext, a plaintext hash or a member key in a column or file. The gateway keeps its own endpoint identity. The `state.rs` records are the whole of what it knows, and a conformance canary plants all three and scans every byte it keeps.
- Overwrite an object. Storage is write-once by name and digest.
- Delete the head's manifest, take a write from a token below the vault's writer epoch, or accept a head, delete or undo the vault key did not sign. It has no vault signing key to forge one.
- Take a delete computed under any head but its current one. The delete's signed preimage carries the head's root name after `generation`, and the gateway refuses (`HEAD_CONFLICT`, carrying the head it has) when that is not its head, so a gateway whose data directory was rolled back never applies a keep set computed from a head it does not have.
- Remove anything the vault key deleted before seven days of the gateway's clock have passed (a gap of more than three sweep intervals is added to every hold, so unwatched time is never counted), or at all while the operator has frozen the vault or while the gateway is in read-only recovery mode.
- Leave an older token alive after a takeover.
- Tell a stranger, another vault's token and an unknown vault apart. All answer `UNAUTHORIZED`.
- Say "backed up". It returns acknowledgements and the client passes them on.

Follow the [signed protocol](protocol.md), [pairing rules](pairing.md) and [operator and housekeeping rules](operations.md). Use the [v0 contract](../../../contracts/backup/spec.md) for formats. Inspect [recovery and retention](recovery.md) before changing deletion.

## Changing the protocol

0. A change to what the vault key signs is a change to `rules::signing` and to `contracts/crypto/gateway-signing-vectors.json` (`CENTRAID_UPDATE_FIXTURES=1 cargo test -p centraid-gateway --test suite signing_vectors::`, once, then without the variable), and the phone calls the same builders. A delete signs `epoch`, `generation`, the head's root name (`head_root`, empty for no head) and `names_digest`; its `DeleteRequest` carries `head_root` too.
1. Put the decision in `rules::engine`. Add request and answer shapes to `rules::wire` and every shared number to `rules::limits`, which both ends import. A new refusal is a closed code in `rules::code` with exactly one status and its companions.
2. Add the adapter side: `src/server/rpc.rs` renders and decides nothing. SQL lives in `src/server/sql/*.sql`; every listing is a seek by key (add it to `sql::LISTINGS` so [plans tests](../../../crates/gateway/tests/suite/plans.rs) sees it); and the schema is a ladder (`sql/ladder/NNN_*.sql`, one transaction per rung, `user_version` counts them).
3. Add the client method in `src/client/mod.rs`, and decide whether it is idempotent: only an idempotent call goes through `retrying` (at most `MAX_RETRIES` repeats after a dropped connection or a `BUSY`). The client dials over `iroh 1.5.0` QUIC (`ALPN = centraid-backup/1`) over direct UDP and/or relay ([transport tests](../../../crates/gateway/tests/suite/transport.rs)), reporting explicit `SelectedPath::{Unknown, Direct, PublicRelay, CustomRelay}` with `relay_custom`.
4. Add a named case to `rules::conformance::CASES`, and a row in `conformance::NAMED` with a test of that name in both conformance files if `tests.md` names one. It runs over the in-memory rules and over the wire, and the two must agree. Add a case in the same change as any new rule.
5. Mirror it in the phone's `Store` trait in the vault's backup store. `centraid-vault` depends on `centraid-gateway` with `default-features = false` (pure rules only, zero I/O), so limits, refusal codes, wire enums and `MemoryStore` (`Gateway<MemoryState>`) all come straight from `centraid_gateway::rules` rather than being restated.
6. Check how the phone hears it: the client's `ClientError::reach()` and `Reach` give the typed outcome (`ok`, `unreachable`, `untrusted`, `too_old`, `pair_again`, `moved`, `frozen`, `busy`); a new refusal code must land in one of them or read as `ok` (the gateway answered). An unknown code reads as "refused for another reason".
7. Update the README tables in the same change.

## Tests

The [gateway suite](../../../crates/gateway/tests/suite/main.rs) lists the modules. Run `cargo test -p centraid-gateway --test suite conformance` for both the in-memory and wire cases. `server::harness::spawn` (behind the `test-harness` feature, never in the release gateway) starts a real iroh QUIC gateway on `127.0.0.1:0` for tests in any crate, and can cut or stall its connection; `spawn_relayed` binds a relay-only gateway for testing `SelectedPath::PublicRelay` / `SelectedPath::CustomRelay`; `harness::put` sends one frame; `knobs().on_committed` says when a frame is committed. Assert on counts, never on seconds. `server::fake` serves the harness's gateway under one named condition on an address a phone can dial (`cargo xtask backup-fake`, [harness.md](harness.md)); it is behind the same feature and `cargo xtask rules` checks its gating like the harness's.
