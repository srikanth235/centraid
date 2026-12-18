# `centraid-blobs`

A vault keeps metadata in SQLite. This crate stores app-owned files and derivatives on the device. An original held by the system photo library can stay there.

- [`ContentHash`](src/hash.rs) identifies bytes by BLAKE3 and encodes references as `blob:blake3-<hex>`.
- [`ByteStore`](src/store.rs) streams writes into temporary files, syncs them and renames them into place. `read` verifies the hash. `path_of` lets the platform open a file in place.
- [`ContentBytes`](src/door.rs) implements the vault’s `BlobStore` interface. It looks for a local file first, then checks the attached ledger for a library identifier the phone can resolve.

The [phone backup code](../core/src/phone) decides what to transfer. Run `cargo test --locked -p centraid-blobs` to check the store, including [eviction](tests/suite/eviction.rs) and [reopening](tests/suite/reopen.rs).
