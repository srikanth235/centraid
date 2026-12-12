# Gateway operation

Use `centraid-gateway --help` for the current command and option schema; [CLI declarations](../../crates/gateway/src/bin/centraid-gateway.rs) are authoritative. The current transport authenticates an iroh EndpointId over QUIC, not an X.509 certificate. A web reverse proxy's TLS termination is not a QUIC forwarding solution.

```sh
centraid-gateway serve --data-dir ~/centraid-gateway
centraid-gateway install --data-dir ~/centraid-gateway --dry-run
```

A systemd user unit follows the login session. On a headless Linux gateway, the operator must arrange `loginctl enable-linger <user>` if it should survive logout; a macOS LaunchAgent runs in its logged-in session. Service enablement is an operator decision separate from writing a unit.

For a container, build from the repository root:

```sh
docker build -f deploy/gateway/Dockerfile -t centraid-gateway .
docker run -d --name centraid-gateway --network host \
  -v centraid-gateway:/var/lib/centraid centraid-gateway
```

Keep that volume durable. It contains the gateway identity as well as its stored backups: replacing it makes every paired phone see another gateway. Host networking keeps announced LAN addresses and mDNS on the network the phone can reach; Docker bridge addresses in a QR are usually unreachable from a phone. Direct paths use UDP; firewall or NAT policy outside this repo can force relay paths. `--relay off` also removes that fallback.

To copy or upgrade a gateway, stop it, preserve the entire data directory, replace the binary/image if needed, then start it over that directory. Copying live SQLite files independently of their WAL is not a consistent backup. A stolen identity can impersonate the gateway even though it cannot decrypt the stored vault: recover into a fresh identity and re-pair, rather than continuing to trust the stolen one.

[Installer](../vps/install.sh) and [service generation](../../crates/gateway/src/server/service.rs) own validation and unit contents; their rules are not repeated here.
