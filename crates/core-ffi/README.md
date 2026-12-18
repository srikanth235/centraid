# `centraid-core-ffi`

Android and iOS call the [Rust core](../core/README.md) through five C functions. The [header](include/centraid.h) defines the signatures. The [ABI contract](CONTRACT.md) covers ownership, concurrency, errors, cancellation and shutdown.

- `centraid_open` takes UTF-8 JSON. The configuration can include the vault seed. Keep it out of logs and diagnostics.
- `centraid_call` and `centraid_next_event` exchange [protobuf messages](../api-proto/README.md). Add operations to the schema to keep the C interface small.
- `centraid_free` releases buffers allocated by Rust. Borrowed inputs stay with the caller.
- `centraid_close` ends the session and wakes blocked event readers.

## Building and checking the binding

Use the [mobile build scripts](../../mobile/README.md) to link the phone builds with `llama` for on-device inference. The optional `debug-fault` feature enables test fault injection.

Run these checks from the repository root. The second command exercises the inference build and needs the native build toolchain.

```sh
cargo test --locked -p centraid-core-ffi
cargo test --locked -p centraid-core-ffi --features llama
```

After an intentional ABI edit, regenerate the header with `CENTRAID_WRITE_HEADER=1 cargo build -p centraid-core-ffi` and review the diff. The [contract tests](tests/contract.rs) and [integration suite](tests/suite) cover buffer handling, symbols and reopening a vault. To isolate marshalling under a nightly toolchain with Miri installed, run `cargo +nightly miri test -p centraid-core-ffi --test suite -- marshal_miri::`.
