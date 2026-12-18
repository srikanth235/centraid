# `centraid-media`

This crate [seals backup objects](src/sealed.rs) and [generates JPEG thumbnails and previews](src/renditions.rs). The [phone](../core/src/phone) chooses when to transfer them.

## Sealed objects

The current format is `centraid-sealed/5` (`CSB5`). It uses deterministic padding and XChaCha20-Poly1305 with vault-bound authentication. Key derivation takes both the root key and the vault identity. Treat all derivation contexts, encoding profiles and framing rules as part of the format.

- **Records** use the pinned zstd profile when compression saves space and the raw profile otherwise. A reference authenticates the expected object name, digest, length and profile. Apply the caller’s plaintext size limit before decompression.
- **File chunks** are named by the chunk hash. A file up to 4 MiB fits in one chunk. Larger files use a sealed manifest with total size and ordered chunk hashes. Verify each chunk and the assembled file against the expected content.
- **Buffer ownership** matters for streaming. The owned APIs reuse input allocations where possible. Reserve framing capacity before calling `seal_blob_chunk_owned`. The size checks and authentication apply to both borrowed and owned paths.

## Verification

Run `cargo test --locked -p centraid-media` from the repository root. The tests cover [sealed objects](tests/suite/sealed5_vectors.rs), [chunk boundaries](tests/suite/chunk_digest_vectors.rs) and [hash and key derivation primitives](tests/suite/primitives.rs).

Only regenerate [the vectors](../../contracts/crypto) for an intentional format or fixture change. Use `CENTRAID_UPDATE_FIXTURES=1 cargo test --locked -p centraid-media` and review the resulting diff.
