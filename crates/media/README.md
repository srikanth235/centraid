# `centraid-media`

This crate seals backup objects and generates JPEG derivatives. The vault chooses transfer policy; this crate takes bytes and returns bytes.

| Module | Behavior |
| --- | --- |
| `sealed` | `centraid-sealed/5` (`CSB5`), deterministic Padmé-padded XChaCha20-Poly1305 objects with vault-bound AAD. |
| `renditions` | JPEG thumbnails and previews generated from image bytes. |

`RecordsNode` names bind the encoding profile and BLAKE3 plaintext hash. Records use pinned zstd level 3 when shorter, or the explicit raw profile. `RecordsRef` carries the name, digest, sealed length and profile in 69 bytes. Opening verifies the reference, canonical compression, framing, AEAD, padding, SIV nonce and plaintext identity.

`open_records_named_owned` and `open_records_owned_bounded` consume the fetched object and enforce a caller's plaintext limit before decompression. Metadata readers use their node-size bound; range readers use 64 KiB. A valid larger Records object cannot expand past either limit.

`BlobChunk` names derive directly from the BLAKE3 chunk hash, so a file no larger than 4 MiB needs no stored references. Thumbnails and originals share this namespace. Larger files have one raw sealed `BlobManifest`, named by the whole-file hash, containing the total size and ordered chunk hashes. Opening checks the expected hash and size; assembly also checks every chunk length and the whole-file hash.

`BackupKeys::from_root` requires the vault's 32-byte identity as well as its root key. The KDF contexts are `centraid backup v5 root`, `centraid backup v5 name`, `centraid backup v5 object` and `centraid backup v5 nonce`. Every context, header field, padding bucket and compression profile is a format commitment. The workspace pins zstd exactly.

`seal_blob_chunk_owned` consumes a buffer with capacity for the framed object and refuses insufficient capacity before changing it. Callers reserve the framed capacity, at most `MAX_OBJECT_BYTES`; framing and encryption then preserve the allocation. `seal_blob_manifest_owned` encodes into its final allocation and drops the consumed hash list before encrypting. The borrowed sealers remain available when the caller keeps its plaintext. `open_blob_chunk_owned` decrypts in the fetched allocation, and `open_blob_manifest_owned` also consumes its ciphertext before decoding the chunk list. Both retain every strict identity and framing check.

The committed vectors are checked and opened by these tests:

- [sealed5_vectors.rs](tests/suite/sealed5_vectors.rs) reads `contracts/crypto/sealed5-vectors.json`, pinning keys, vault identity, all three object kinds, names, nonces, framing and digests.
- [chunk_digest_vectors.rs](tests/suite/chunk_digest_vectors.rs) reads `contracts/crypto/chunk-digest-vectors.json`, pinning object sizes and digests at chunk boundaries.
- [primitives.rs](tests/suite/primitives.rs) reads `contracts/crypto/blake3-vectors.json`, pinning the keyed hash and KDF primitives.

`CENTRAID_UPDATE_FIXTURES=1 cargo test -p centraid-media` regenerates these fixtures and still compares the results. Tests also cover authenticated malformed frames, cross-vault substitution, manifest bounds, buffer reuse and oversized inputs.
