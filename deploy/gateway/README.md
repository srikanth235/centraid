# Running a Centraid gateway

Use the [deployment guide](../README.md) to install the binary or run the container. A family can use one gateway for several independent vaults. Each vault pairs with one gateway and has one phone that writes its backups. Use a fresh pairing code for each family member and keep each vault’s recovery key separate.

## First pairing

```sh
centraid-gateway serve
```

`serve` and `pair` keep their data in `~/centraid-gateway`. Give `--data-dir` (or set `CENTRAID_GATEWAY_DATA_DIR`) to use another directory, and give both commands the same one.

On a fresh directory, the gateway creates its identity and prints a short pairing code and QR code. Keep them private. On the phone, open **Backup → Pair a backup device** and enter the code or scan the QR. Check that the safety number matches the one printed by the running gateway.

The [pairing secret](../../crates/gateway/src/rules/limits.rs) is single-use and expires after one hour. To get a fresh code while the gateway runs, open another terminal. The other commands still take the directory.

```sh
centraid-gateway pair
centraid-gateway health --data-dir "$HOME/centraid-gateway"
```

Check the phone’s status for waiting files. Use **Check my backup** on the phone to verify recovery. Keep the 24-word recovery key somewhere safe away from the phone. Recovery also requires access to the backup.

## Reaching the gateway

- **Direct connection.** The default bind address is `0.0.0.0:8443`. Allow UDP for direct QUIC traffic on the selected network. If you forward a port, forward UDP. Use `--announce` to supply additional reachable addresses.
- **Relay.** The default configuration supports public relay and Pkarr discovery. On a public relay, records and previews can transfer while large originals wait for a direct path. Use `--relay` with a URL to configure a custom relay.
- **LAN only.** Use `--relay off` at startup and keep the recovery QR. Preserve that choice when installing a service. Local discovery depends on network support for multicast.

The phone authenticates the gateway’s endpoint identity. An HTTP reverse proxy cannot terminate the gateway connection. See [transport and discovery](../../crates/gateway/README.md#the-protocol).

## Protect the data directory

Stop the gateway before copying the entire directory, including its identity key, catalog, journals and packs. Keep the copy private. When moving machines, stop the old instance and start only one instance with that identity. After a move or rollback, verify the backup from the phone before freeing local originals. An older copy may lack recent data or invalidate previous acknowledgements.

For upgrades, retain the directory and replace the binary or image. If the gateway reports catalog recovery, preserve the directory before attempting a rebuild. See [storage and recovery](../../crates/gateway/README.md#the-data-directory).
