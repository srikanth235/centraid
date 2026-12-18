# Deploying a backup gateway

Choose one machine you control and keep its data directory on persistent storage. Centraid encrypts data on the phone and connects to the gateway over QUIC. The gateway stores ciphertext and cannot decrypt the vault.

Start with the [operator guide](gateway/README.md) for pairing, network choices, verification and recovery. For a source build, run `cargo build --locked --release -p centraid-gateway --bin centraid-gateway` from the repository root. The executable is in the release directory under your Cargo target directory.

## The service units

For a binary on your path, preview the unit before installing it.

```sh
centraid-gateway install --data-dir "$HOME/centraid-gateway" --dry-run
centraid-gateway install --data-dir "$HOME/centraid-gateway"
```

The [unit generator](../crates/gateway/src/server/service.rs) writes a systemd user unit on Linux or a LaunchAgent on macOS. Follow the printed instructions to enable it. Pass the same network options you want the service to use, including `--relay off` for LAN-only operation. Ensure the account can access the executable and the data directory. A Linux user service may need login lingering to run while logged out.

## Docker on Linux

Build from the repository root. Host networking gives the gateway the machine’s reachable addresses and UDP socket. The volume preserves its identity and backups across container replacement.

```sh
docker build -f deploy/gateway/Dockerfile -t centraid-gateway .
docker run -d --name centraid-gateway --network host \
  -v centraid-gateway:/var/lib/centraid centraid-gateway
docker logs centraid-gateway
docker exec centraid-gateway centraid-gateway health --data-dir /var/lib/centraid
```

Keep the initial logs private because they include the pairing secret. The [image](gateway/Dockerfile) runs as an unprivileged user. Its health check exercises the gateway client. A successful check cannot establish that the phone can reach the gateway or restore a backup.

## Linux installer

From a checkout, use [the installer entry point](../scripts/install-gateway.sh). A remote bootstrap requires `CENTRAID_REF` pinned to a full commit SHA. The [VPS installer](vps/install.sh) checks release checksums and the operator binary’s identity. It installs the gateway when the archive contains it. The [build matrix](../.github/workflows/lane-prebuilt-core.yml) includes it for Linux and macOS targets.

`--with-service` shows how to install the service. Adding `--yes` writes the unit. Enabling it remains a separate step.
