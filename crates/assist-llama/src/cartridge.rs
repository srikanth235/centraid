//! Disk-backed KV-Cartridge static-prefix snapshot store.
//!
//! Snapshots are keyed by `(base_sha256, adapter_sha256, protocol_hash, prefix_hash,
//! engine_format_version)` and automatically invalidated and pruned when any key component
//! changes.

use std::fs;
use std::path::{Path, PathBuf};

use centraid_assist::model::KvCartridgeKey;
use serde::{Deserialize, Serialize};

/// Bump whenever llama.cpp's session/KV snapshot binary layout changes.
pub const ENGINE_FORMAT_VERSION: u32 = 1;

const CARTRIDGE_EXT: &str = "kvcart";
const META_EXT: &str = "meta.json";

/// Metadata sidecar stored beside a `.kvcart` snapshot file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CartridgeMeta {
    pub engine_format_version: u32,
    pub base_sha256: String,
    pub adapter_sha256: Option<String>,
    pub protocol_hash: String,
    pub prefix_hash: String,
    pub token_count: u32,
}

impl CartridgeMeta {
    #[must_use]
    pub fn matches(&self, key: &KvCartridgeKey) -> bool {
        self.engine_format_version == ENGINE_FORMAT_VERSION
            && self.base_sha256 == key.base_sha256
            && self.adapter_sha256 == key.adapter_sha256
            && self.protocol_hash == key.protocol_hash
            && self.prefix_hash == key.prefix_hash
    }
}

/// Manages disk-backed static-prefix KV-Cartridge files in one cache directory.
#[derive(Debug, Clone)]
pub struct CartridgeStore {
    dir: PathBuf,
}

impl CartridgeStore {
    #[must_use]
    pub const fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Deterministic filename stem derived from all cartridge key fields and engine version.
    #[must_use]
    pub fn stem(key: &KvCartridgeKey) -> String {
        let mut h1: u64 = 0xcbf2_9ce4_8422_2325;
        let mut h2: u64 = 0x8422_2325_cbf2_9ce4;
        let mut mix = |bytes: &[u8]| {
            for &b in bytes {
                h1 ^= u64::from(b);
                h1 = h1.wrapping_mul(0x0100_0000_01b3);
                h2 = h2.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ u64::from(b);
            }
            h1 ^= 0xff;
            h1 = h1.wrapping_mul(0x0100_0000_01b3);
            h2 = h2.rotate_left(13) ^ h1;
        };
        mix(&ENGINE_FORMAT_VERSION.to_le_bytes());
        mix(key.base_sha256.as_bytes());
        mix(key.adapter_sha256.as_deref().unwrap_or("none").as_bytes());
        mix(key.protocol_hash.as_bytes());
        mix(key.prefix_hash.as_bytes());
        format!("kv-{h1:016x}{h2:016x}")
    }

    #[must_use]
    pub fn cartridge_path(&self, key: &KvCartridgeKey) -> PathBuf {
        self.dir
            .join(format!("{}.{CARTRIDGE_EXT}", Self::stem(key)))
    }

    #[must_use]
    pub fn meta_path(&self, key: &KvCartridgeKey) -> PathBuf {
        self.dir.join(format!("{}.{META_EXT}", Self::stem(key)))
    }

    /// Returns the cartridge file path if a valid, matching snapshot is present on disk.
    ///
    /// Stale or corrupted snapshots are removed automatically so the caller rebuilds cleanly.
    #[must_use]
    pub fn lookup(&self, key: &KvCartridgeKey) -> Option<PathBuf> {
        let cart = self.cartridge_path(key);
        let meta_path = self.meta_path(key);
        if !cart.is_file() || !meta_path.is_file() {
            return None;
        }
        let Ok(raw) = fs::read_to_string(&meta_path) else {
            self.invalidate(key);
            return None;
        };
        let Ok(meta) = serde_json::from_str::<CartridgeMeta>(&raw) else {
            self.invalidate(key);
            return None;
        };
        if !meta.matches(key) {
            self.invalidate(key);
            return None;
        }
        Some(cart)
    }

    /// Ensures the cache directory exists and returns the target `.kvcart` path for writing.
    ///
    /// # Errors
    /// Returns an I/O error if the cache directory cannot be created.
    pub fn prepare_write(&self, key: &KvCartridgeKey) -> std::io::Result<PathBuf> {
        fs::create_dir_all(&self.dir)?;
        Ok(self.cartridge_path(key))
    }

    /// Atomically records metadata for a newly written cartridge and prunes older snapshots.
    ///
    /// # Errors
    /// Returns an I/O error if the metadata sidecar cannot be saved or stale snapshots cannot be pruned.
    pub fn record_saved(&self, key: &KvCartridgeKey, token_count: u32) -> std::io::Result<()> {
        fs::create_dir_all(&self.dir)?;
        let meta = CartridgeMeta {
            engine_format_version: ENGINE_FORMAT_VERSION,
            base_sha256: key.base_sha256.clone(),
            adapter_sha256: key.adapter_sha256.clone(),
            protocol_hash: key.protocol_hash.clone(),
            prefix_hash: key.prefix_hash.clone(),
            token_count,
        };
        let encoded = serde_json::to_vec(&meta)
            .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
        let target = self.meta_path(key);
        let tmp = target.with_extension("meta.tmp");
        fs::write(&tmp, encoded)?;
        fs::rename(&tmp, &target)?;
        self.prune_except(&Self::stem(key))
    }

    /// Deletes the snapshot and sidecar for `key`, if present.
    pub fn invalidate(&self, key: &KvCartridgeKey) {
        let _ = fs::remove_file(self.cartridge_path(key));
        let _ = fs::remove_file(self.meta_path(key));
    }

    fn prune_except(&self, keep_stem: &str) -> std::io::Result<()> {
        for entry in fs::read_dir(&self.dir)? {
            let entry = entry?;
            let name = entry.file_name();
            let Some((stem, extension)) = name.to_str().and_then(|name| name.split_once('.'))
            else {
                continue;
            };
            if stem != keep_stem
                && matches!(extension, CARTRIDGE_EXT | META_EXT)
                && stem.strip_prefix("kv-").is_some_and(|hash| {
                    hash.len() == 32 && hash.bytes().all(|b| b.is_ascii_hexdigit())
                })
                && let Err(error) = fs::remove_file(entry.path())
                && error.kind() != std::io::ErrorKind::NotFound
            {
                return Err(error);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_store(label: &str) -> CartridgeStore {
        let dir = std::env::temp_dir().join(format!(
            "centraid-kvcart-{label}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("temp dir");
        CartridgeStore::new(dir)
    }

    fn key(adapter: Option<&str>, protocol: &str) -> KvCartridgeKey {
        KvCartridgeKey {
            base_sha256: "a".repeat(64),
            adapter_sha256: adapter.map(str::to_owned),
            protocol_hash: protocol.to_owned(),
            prefix_hash: "prefix-v1".to_owned(),
        }
    }

    #[test]
    fn cartridge_hit_miss_and_key_invalidation() {
        let store = temp_store("hit-miss");
        let k1 = key(Some("b"), "proto-1");
        assert!(store.lookup(&k1).is_none());

        let path = store.prepare_write(&k1).expect("prepare");
        fs::write(&path, b"kv-snapshot-bytes").expect("write");
        let unrelated = store.dir().join("kv-other.kvcart");
        fs::write(&unrelated, b"unrelated").expect("fixture");
        store.record_saved(&k1, 180).expect("record");
        assert!(unrelated.exists());

        assert_eq!(store.lookup(&k1), Some(path.clone()));

        let k2 = key(Some("c"), "proto-1");
        assert!(store.lookup(&k2).is_none());

        let path2 = store.prepare_write(&k2).expect("prepare k2");
        fs::write(&path2, b"kv-snapshot-v2").expect("write k2");
        store.record_saved(&k2, 182).expect("record k2");

        assert_eq!(store.lookup(&k2), Some(path2));
        assert!(
            !path.exists(),
            "old cartridge is pruned once a new snapshot is recorded"
        );

        let _ = fs::remove_dir_all(store.dir());
    }

    #[test]
    fn mismatched_engine_version_invalidates_snapshot() {
        let store = temp_store("version");
        let k = key(None, "proto-1");
        let path = store.prepare_write(&k).expect("prepare");
        fs::write(&path, b"kv-bytes").expect("write");
        let stale_meta = CartridgeMeta {
            engine_format_version: ENGINE_FORMAT_VERSION + 99,
            base_sha256: k.base_sha256.clone(),
            adapter_sha256: k.adapter_sha256.clone(),
            protocol_hash: k.protocol_hash.clone(),
            prefix_hash: k.prefix_hash.clone(),
            token_count: 100,
        };
        fs::write(
            store.meta_path(&k),
            serde_json::to_vec(&stale_meta).unwrap(),
        )
        .expect("write stale meta");

        assert!(store.lookup(&k).is_none());
        assert!(!path.exists(), "invalidated snapshot file is deleted");

        let _ = fs::remove_dir_all(store.dir());
    }
}
