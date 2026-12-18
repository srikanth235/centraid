# Locker secrets and files

The [phone core](../../../core/src/screens.rs) derives the Locker key from the member’s recovery seed and vault index after the phone’s owner check. It holds the key in memory for the unlocked Locker session and drops the session on relock. The vault stores the key generation identifier. The same recovery words and vault index reproduce the key through [identity derivation](../../../identity/src/derive.rs).

## What is encrypted

The [cell](locker_key.rs) and [file](sealed_file.rs) formats use **XChaCha20-Poly1305** with a fresh random 24-byte nonce for each value or file chunk.

| Format | Protection |
| --- | --- |
| `lk1:` | Secret fields, one-time-code seeds, private keys and sensitive file metadata. Authentication binds a value to its row and key generation. |
| `lkf1` | File bytes are sealed before entering the content store. The blob hash identifies the ciphertext. Authentication binds each chunk to the file header, field, generation, position and final-chunk flag, so truncation and reordering are detected. |

`is_locker_ciphertext` checks the structure of a cell. Only authenticated decryption verifies its contents. Ordinary app reads cannot access sealed columns. The core uses dedicated reads that return ciphertext and checks the unlocked session for reveal and export. Stored secrets stay out of Chat.

Locker encryption also applies inside a [sealed backup](../../../media/README.md). The gateway cannot open either layer.

## Verification

Run from the repository root. The [file vectors](../../tests/vectors/lkf1.json) cover the on-disk format. The [read registry tests](../../../domain/tests/suite/read_registry.rs) check the boundary for ordinary app queries.

```sh
cargo test --locked -p centraid-vault --test suite -- locker_plaintext_gate:: locker_files:: locker_search:: locker_wall::
cargo test --locked -p centraid-domain --test suite -- read_registry::
```
