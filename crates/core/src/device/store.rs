//! WHERE THE CORE KEEPS ITS DEVICE STATE: one value per key, outside the vault. The shells keep
//! their own keys in the platform stores; the registry lists those too, and this module only
//! stores the core's.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use super::registry::{self, KeyError};

static NEXT_TEMP_FILE: AtomicU64 = AtomicU64::new(1);

pub trait DeviceStore: Send + Sync {
    /// # Errors
    /// The store’s I/O failure.
    fn get(&self, key: &str) -> io::Result<Option<String>>;

    /// # Errors
    /// The store’s I/O failure.
    fn put(&self, key: &str, value: &str) -> io::Result<()>;

    /// # Errors
    /// The store’s I/O failure.
    fn delete(&self, key: &str) -> io::Result<()>;

    /// The keys that start with `prefix`.
    ///
    /// # Errors
    /// The store’s I/O failure.
    fn list(&self, prefix: &str) -> io::Result<Vec<String>>;
}

#[derive(Default)]
pub struct MemoryStore {
    map: Mutex<BTreeMap<String, String>>,
}

impl MemoryStore {
    fn values(&self) -> io::Result<std::sync::MutexGuard<'_, BTreeMap<String, String>>> {
        self.map
            .lock()
            .map_err(|_| io::Error::other("device store lock poisoned"))
    }
}

impl DeviceStore for MemoryStore {
    fn get(&self, key: &str) -> io::Result<Option<String>> {
        Ok(self.values()?.get(key).cloned())
    }

    fn put(&self, key: &str, value: &str) -> io::Result<()> {
        self.values()?.insert(key.to_owned(), value.to_owned());
        Ok(())
    }

    fn delete(&self, key: &str) -> io::Result<()> {
        self.values()?.remove(key);
        Ok(())
    }

    fn list(&self, prefix: &str) -> io::Result<Vec<String>> {
        Ok(self
            .values()?
            .keys()
            .filter(|key| key.starts_with(prefix))
            .cloned()
            .collect())
    }
}

/// One file per key in a folder the platform backs up nowhere; a write goes through a temp file
/// and a rename, so a crash leaves the old value or the new one.
pub struct DirStore {
    root: PathBuf,
}

impl DirStore {
    /// # Errors
    /// The folder cannot be made.
    pub fn open(root: impl Into<PathBuf>) -> io::Result<Self> {
        let root = root.into();
        std::fs::create_dir_all(&root)?;
        Ok(Self { root })
    }

    fn file(&self, key: &str) -> PathBuf {
        let mut name = String::with_capacity(key.len());
        for byte in key.bytes() {
            if byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_') {
                name.push(char::from(byte));
            } else {
                name.push_str(&format!("%{byte:02x}"));
            }
        }
        self.root.join(name)
    }

    fn key_of(name: &str) -> Option<String> {
        let bytes = name.as_bytes();
        let mut out = Vec::with_capacity(bytes.len());
        let mut at = 0;
        while at < bytes.len() {
            if bytes[at] == b'%' {
                let hex = std::str::from_utf8(bytes.get(at + 1..at + 3)?).ok()?;
                out.push(u8::from_str_radix(hex, 16).ok()?);
                at += 3;
            } else {
                out.push(bytes[at]);
                at += 1;
            }
        }
        String::from_utf8(out).ok()
    }

    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }
}

impl DeviceStore for DirStore {
    fn get(&self, key: &str) -> io::Result<Option<String>> {
        match std::fs::read_to_string(self.file(key)) {
            Ok(text) => Ok(Some(text)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn put(&self, key: &str, value: &str) -> io::Result<()> {
        let file = self.file(key);
        let (temp, mut output) = loop {
            let serial = NEXT_TEMP_FILE.fetch_add(1, Ordering::Relaxed);
            let temp = self.root.join(format!(
                ".centraid-device-{}-{serial}.tmp",
                std::process::id()
            ));
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temp)
            {
                Ok(output) => break (temp, output),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        };
        let write = std::io::Write::write_all(&mut output, value.as_bytes())
            .and_then(|()| output.sync_all());
        drop(output);
        if let Err(error) = write {
            let _ = std::fs::remove_file(&temp);
            return Err(error);
        }
        if let Err(error) = std::fs::rename(&temp, file) {
            let _ = std::fs::remove_file(&temp);
            return Err(error);
        }
        #[cfg(unix)]
        if let Ok(dir) = std::fs::File::open(&self.root) {
            let _ = dir.sync_all();
        }
        Ok(())
    }

    fn delete(&self, key: &str) -> io::Result<()> {
        match std::fs::remove_file(self.file(key)) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }

    fn list(&self, prefix: &str) -> io::Result<Vec<String>> {
        let mut keys = Vec::new();
        for entry in std::fs::read_dir(&self.root)? {
            let name = entry?.file_name();
            let Some(name) = name.to_str() else { continue };
            if name.starts_with(".centraid-device-") && name.ends_with(".tmp") {
                continue;
            }
            if let Some(key) = Self::key_of(name)
                && key.starts_with(prefix)
            {
                keys.push(key);
            }
        }
        keys.sort();
        Ok(keys)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error(transparent)]
    Key(#[from] KeyError),
    #[error("Locker values are never kept in room drafts")]
    LockerDraft,
    #[error("not a Core-owned device/settings value")]
    NotCoreOwned,
    #[error(transparent)]
    Io(#[from] io::Error),
}

/// A store that writes only what the registry lists, and JSON only with its `"v"`.
pub struct Checked<S: DeviceStore> {
    inner: S,
}

impl<S: DeviceStore> Checked<S> {
    #[must_use]
    pub fn new(inner: S) -> Self {
        Self { inner }
    }

    pub fn get(&self, key: &str) -> Result<Option<String>, StoreError> {
        self.inner.get(key).map_err(Into::into)
    }

    pub fn put(&self, key: &str, value: &str) -> Result<(), StoreError> {
        registry::check(key, value)?;
        self.inner.put(key, value).map_err(Into::into)
    }

    pub fn put_core_owned(&self, key: &str, value: &str) -> Result<(), StoreError> {
        require_core_key(key)?;
        self.put(key, value)
    }

    pub fn delete(&self, key: &str) -> Result<(), StoreError> {
        registry::find(key).ok_or_else(|| KeyError::Unlisted(key.to_owned()))?;
        self.inner.delete(key).map_err(Into::into)
    }

    pub fn delete_core_owned(&self, key: &str) -> Result<(), StoreError> {
        require_core_key(key)?;
        self.inner.delete(key).map_err(Into::into)
    }

    pub fn list(&self, prefix: &str) -> Result<Vec<String>, StoreError> {
        self.inner.list(prefix).map_err(Into::into)
    }
}

fn require_core_key(key: &str) -> Result<(), StoreError> {
    if key
        .strip_prefix("draft.")
        .and_then(|tail| tail.split_once('.'))
        .is_some_and(|(_, kind)| kind == "locker" || kind.starts_with("locker_"))
    {
        return Err(StoreError::LockerDraft);
    }
    let declaration = registry::find(key).ok_or_else(|| KeyError::Unlisted(key.to_owned()))?;
    if declaration.owner != registry::Owner::Core
        || !matches!(
            declaration.place,
            registry::Place::Device | registry::Place::Settings
        )
    {
        return Err(StoreError::NotCoreOwned);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn a_dir_store_round_trips_keys_with_dots_and_odd_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let store = DirStore::open(dir.path().join("device")).unwrap();
        store.put("draft.v1.note", "{\"v\":1}").unwrap();
        store.put("grant.a/b c", "x").unwrap();
        assert_eq!(
            store.get("draft.v1.note").unwrap().as_deref(),
            Some("{\"v\":1}")
        );
        assert_eq!(store.get("nothing").unwrap(), None);
        assert_eq!(store.list("grant.").unwrap(), ["grant.a/b c"]);
        store.delete("draft.v1.note").unwrap();
        store.delete("draft.v1.note").unwrap();
        assert!(store.list("").unwrap().len() == 1);
    }

    #[test]
    fn concurrent_puts_to_one_key_use_distinct_atomic_temporary_files() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(DirStore::open(dir.path().join("device")).unwrap());
        let writers: Vec<_> = (0..32)
            .map(|index| {
                let store = Arc::clone(&store);
                std::thread::spawn(move || store.put("settings.details", &format!("value-{index}")))
            })
            .collect();
        for writer in writers {
            writer.join().unwrap().unwrap();
        }
        let value = store.get("settings.details").unwrap().unwrap();
        assert!(value.starts_with("value-"));
        assert_eq!(store.list("").unwrap(), ["settings.details"]);
    }

    #[test]
    fn trusted_core_room_writes_are_owner_and_place_scoped() {
        let dir = tempfile::tempdir().unwrap();
        let store = Checked::new(DirStore::open(dir.path().join("device")).unwrap());
        store.put_core_owned("draft.v1.note", r#"{"v":1}"#).unwrap();
        assert_eq!(
            store.get("draft.v1.note").unwrap().as_deref(),
            Some(r#"{"v":1}"#)
        );
        store.delete_core_owned("draft.v1.note").unwrap();
        assert!(store.get("draft.v1.note").unwrap().is_none());
        assert!(
            store
                .put_core_owned("draft.v1.locker_item", r#"{"v":1,"title":"Private"}"#)
                .is_err()
        );
        assert!(store.delete_core_owned("draft.v1.locker_item").is_err());
        assert!(store.get("draft.v1.locker_item").unwrap().is_none());
        assert!(store.put_core_owned("grant.sample", "bookmark").is_err());
        store
            .put_core_owned("follow.contacts", r#"{"v":1}"#)
            .expect("Core owns the registered follow snapshot");
        store.delete_core_owned("follow.contacts").unwrap();
        assert!(store.put_core_owned("locker.key", "secret").is_err());
        assert!(store.put_core_owned("recovery-seed", "secret").is_err());
        assert!(matches!(
            store.put("follow.health", "bad JSON"),
            Err(StoreError::Key(KeyError::NotJson(_)))
        ));
        std::fs::remove_dir_all(store.inner.root()).unwrap();
        assert!(matches!(
            store.put("follow.health", r#"{"v":1}"#),
            Err(StoreError::Io(_))
        ));
    }
}
