# `centraid-api-proto`

The [`centraid.core.v1` schema](proto/centraid/core/v1) defines the messages exchanged by the Android and iOS apps and the [Rust core](../core/README.md). Start with [`envelope.proto`](proto/centraid/core/v1/envelope.proto) for requests, responses and events. The [C ABI](../core-ffi/CONTRACT.md) carries the encoded bytes. The [backup gateway](../gateway/README.md) has its own protocol.

## Changing a message

1. Edit the schema and update the producers and consumers together. Register new files in [`build.rs`](build.rs). Cargo uses `protox` and `prost-build` to generate Rust in the build directory.
2. Check [`buf.yaml`](../../buf.yaml) when adding a file. Android persists `ScheduleNotifications`, so `notify_screens.proto` keeps the full `WIRE_JSON` checks. The other files have narrower deletion rules. Review the Android cache version when changing the persisted message.
3. Rebuild the [mobile bindings](../../mobile/README.md) and run the schema tests from the repository root.

```sh
cargo test --locked -p centraid-api-proto
cargo xtask gate --profile pr --lane buf
```

The [tests](tests/suite) check the source tree and message round trips. The [gate](../xtask/src/gate.rs) uses Buf for lint and compatibility checks. Install Buf to run that lane locally. Breaking-change comparisons start with the first `v*` release tag.
