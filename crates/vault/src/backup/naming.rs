//! The vault's side of `centraid-sealed/4`'s naming (#1080 ruling 4, #1209, #1212).
//!
//! **The database plus the words is the whole index.** An object's name is a
//! keyed hash of its own plaintext, so the names a vault's content implies
//! are computed from the bytes, never recorded.
//!
//! ## THE ROOT KEY ARRIVES AS BYTES
//!
//! [`keys_from_root`] takes the 32 bytes `seed / vault'(i) / root'` derives
//! (`centraid_identity`'s `VaultKeys::root`), not that crate's type: this
//! crate does not depend on `crates/identity`, and a restore holds the key
//! before it holds a vault to ask.

pub use centraid_media::sealed::{BackupKeys, Digest, Name, PlaintextHash};

/// The vault's backup keys, from its root key.
#[must_use]
pub fn keys_from_root(root_key: &[u8; 32]) -> BackupKeys {
    BackupKeys::from_root(root_key)
}

/// Ordered walk of `blob`'s unique `hash` index (`tests/index_walks.rs` plans it).
pub const CONTENT_HASHES: &str = "SELECT hash, size FROM blob ORDER BY hash";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blobs_bytes_imply_its_names_and_nothing_records_them() {
        let body = "Milk, bread and the backup plane.";
        let keys = keys_from_root(&[9; 32]);
        let sealed = centraid_media::sealed::seal(
            &keys,
            centraid_media::sealed::Class::Originals,
            body.as_bytes(),
        )
        .expect("seals");
        assert_eq!(
            sealed.name,
            centraid_media::sealed::name_of(
                &keys,
                centraid_media::sealed::Class::Originals,
                body.as_bytes()
            )
        );
    }
}
