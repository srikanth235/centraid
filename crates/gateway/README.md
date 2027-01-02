# Centraid gateway

The gateway holds encrypted backups on a machine the member controls. One gateway can hold backups for several independent vaults. Each phone vault pairs with one gateway. The phone seals content, signs changes and decides when to transfer. The gateway can check stored bytes without having the keys to open them.

[Run a gateway](../../deploy/gateway/README.md) · [Deploy a service or container](../../deploy/README.md) · [Backup specification](../../contracts/backup/spec.md) · [Verification cases](../../contracts/backup/tests.md)

## The protocol

The [client](src/client/) and [listener](src/server/serve.rs) exchange framed messages over iroh QUIC. The phone authenticates the gateway’s Ed25519 endpoint identity. A direct path uses UDP. Public or custom relays can provide connectivity when a direct path is unavailable. LAN-only operation disables the relay. See [discovery](src/rules/discovery.rs) and [Pkarr](src/client/pkarr.rs) for how the phone can find a backup without a public vault listing.

The [wire types](src/rules/wire.rs) define operations and responses. [Protocol limits](src/rules/limits.rs) define the accepted version, sizes, rates and expiry windows. The [rules engine](src/rules/engine.rs) owns the state transitions shared by memory and persistent implementations.

- **Pairing.** A fresh pairing requires a single-use secret and proof of the vault key. The gateway stores token hashes. Compare the safety number on both devices. A stolen pairing code could be spent first on somebody else’s vault.
- **Recovery.** Read access lets the phone verify a backup before claiming the next writer epoch. A successful claim prevents the previous writer from committing. [Signatures](src/rules/signing.rs), ordering and replay checks protect the head and destructive operations.
- **Transfer.** [Bundle frames](src/rules/bundle.rs) carry sealed objects. Acknowledging the records checkpoint does not prove that every original is present. The phone tracks required content separately.
- **Continuity.** The runtime identity fences in-flight work. The authenticated catalog history lets the phone distinguish a normal restart from a rollback or rebuild. The phone withdraws trust when it cannot establish continuity.
- **Errors.** Use [refusal codes](src/rules/code.rs) and the returned evidence to distinguish a missing object, a stale writer, a transient failure and a request that needs correction. Member-facing wording belongs on the phone.

## The data directory

The [endpoint key](src/server/identity.rs) identifies this gateway. [SQLite state](src/server/state.rs) tracks vaults, token hashes, checkpoints, holds and object locations. The [object store](src/server/store.rs) uses packfiles. Per-vault journals retain evidence used for recovery. Protect the entire directory together.

A missing or inconsistent catalog can leave the gateway in read-only recovery mode. Preserve an offline copy first. [Catalog recovery](src/server/recovery.rs) reconstructs state from available pack entries and verified journal records. It cannot recover lost bytes. Verify the result on the phone. See [failure and rollback tests](tests/suite/catalog_recovery.rs).

## The sweeps

The running gateway schedules [maintenance](src/server/sweeps.rs), including purging eligible holds, reclaiming pack space and checking integrity. A deletion normally enters a grace period. A freeze suspends writes and purge. Scrubbing verifies stored digests and flags damage so the phone can resend missing content if it still has it.

## The CLI

Build with the default features. From the repository root, inspect the [command definitions](src/bin/centraid-gateway.rs) or run the executable’s help.

```sh
cargo run --locked -p centraid-gateway --bin centraid-gateway -- --help
```

| Task | Command |
| --- | --- |
| Start the gateway or issue another one-time code | `serve` or `pair` |
| List pairings and revoke access | `pairings` and its `revoke` subcommand |
| Check reachability or verify stored bytes | `health` or `scrub` |
| Recover a damaged catalog | `rebuild-catalog` |
| Preview service setup | `install --dry-run` |

Use `--data-dir` consistently. See [network options](../../deploy/gateway/README.md#reaching-the-gateway) and [service setup](../../deploy/README.md#the-service-units).

For a specific vault, read `vault --help` and verify its short ID against `pairings`. The [operator controls](src/server/operator.rs) include freezing, unfreezing and undoing held deletes. **Purge now and delete vault are irreversible.** Both require explicit confirmation. Purge requires an unfrozen vault and whole-vault deletion requires a freeze.

## Development and tests

The [crate features](Cargo.toml) separate the phone client from the gateway deployment. Keep fault injection confined to the test harness. The [conformance suite](src/rules/conformance.rs) exercises the same rules [in memory](tests/suite/conformance.rs) and [over the wire](tests/suite/conformance_wire.rs).

```sh
cargo test --locked -p centraid-gateway
```

For member-facing failures, use the [disposable gateway harness](../../.agents/skills/backup/harness.md).
