pub use centraid_media::sealed::{BackupKeys, Digest, Name, PlaintextHash};

#[must_use]
pub fn keys_from_root(root_key: &[u8; 32], vault_id: &[u8; 32]) -> BackupKeys {
    BackupKeys::from_root(root_key, vault_id)
}

pub const CONTENT_HASHES: &str = "SELECT hash, size FROM blob ORDER BY hash";
