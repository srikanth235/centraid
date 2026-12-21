use super::{
    DbKey, Result, VaultError, apply_db_key_sqlite, format_raw_hex_key, quick_check,
    sync_directory, sync_file,
};
use rusqlite::{Connection, OpenFlags};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};
use zeroize::Zeroizing;

static ROOTS: Mutex<BTreeMap<PathBuf, Weak<DbKey>>> = Mutex::new(BTreeMap::new());

pub struct Protection {
    root: PathBuf,
    key: Arc<DbKey>,
    failed: BTreeSet<PathBuf>,
}

impl Drop for Protection {
    fn drop(&mut self) {
        let mut roots = ROOTS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if Arc::strong_count(&self.key) == 1 {
            roots.remove(&self.root);
        }
    }
}

fn refused() -> VaultError {
    VaultError::Invariant {
        context: "cannot open protected storage".into(),
    }
}

impl Protection {
    #[must_use]
    pub fn can_initialize(root: &Path) -> bool {
        [".sqlcipher", ".sqlcipher.pending"]
            .iter()
            .all(|name| matches!(root.join(name).try_exists(), Ok(false)))
    }

    #[must_use]
    pub fn skipped(&self, home: &Path) -> bool {
        home.file_name()
            .is_some_and(|name| self.failed.contains(Path::new(name)))
    }

    pub fn import_demo(&mut self) {
        let home = self.root.join("demo-vault");
        if !self.skipped(&home)
            && home.symlink_metadata().is_ok_and(|m| m.is_dir())
            && fs::read(home.join(".centraid-demo-vault"))
                .is_ok_and(|v| v == b"centraid-demo-vault-v1\n")
            && convert_home(&home, &self.key).is_err()
        {
            self.failed.insert("demo-vault".into());
        }
    }

    pub fn matches_secret(root: &Path, secret: &[u8; 32]) -> Result<bool> {
        let marker = root.join(".sqlcipher");
        let pending = root.join(".sqlcipher.pending");
        let path = if marker.try_exists()? {
            marker
        } else if pending.try_exists()? {
            pending
        } else {
            return Ok(true);
        };
        Ok(fs::read(path)?
            == blake3::keyed_hash(secret, b"centraid/local/sqlcipher/check/v1").as_bytes())
    }

    pub fn mount(root: &Path, secret: [u8; 32]) -> Result<Self> {
        fs::create_dir_all(root)?;
        let root = root.canonicalize()?;
        let mut roots = ROOTS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let key = match roots.get(&root).and_then(Weak::upgrade) {
            Some(existing) if existing.0 == secret => existing,
            Some(_) => return Err(refused()),
            None => Arc::new(DbKey(secret)),
        };
        let marker = root.join(".sqlcipher");
        let mut failed = BTreeSet::new();
        if !Self::matches_secret(&root, &key.0)? {
            return Err(refused());
        }
        if !marker.try_exists()? {
            let pending = root.join(".sqlcipher.pending");
            if !pending.try_exists()? {
                let check = blake3::keyed_hash(&key.0, b"centraid/local/sqlcipher/check/v1");
                let tmp = root.join(".sqlcipher.new");
                fs::write(&tmp, check.as_bytes())?;
                sync_file(&tmp)?;
                fs::rename(tmp, &pending)?;
                sync_directory(&pending)?;
            }
            for entry in fs::read_dir(&root)? {
                let entry = entry?;
                if !entry.file_type()?.is_dir() {
                    continue;
                }
                let home = entry.path();
                if convert_home(&home, &key).is_err() {
                    failed.insert(entry.file_name().into());
                }
            }
            if failed.is_empty() {
                fs::rename(pending, &marker)?;
                sync_directory(&marker)?;
            }
        }
        roots.insert(root.clone(), Arc::downgrade(&key));
        Ok(Self { root, key, failed })
    }
}

fn convert_home(home: &Path, key: &DbKey) -> Result<()> {
    let database = derive(key, home, false)?;
    convert(&home.join("vault.db"), &database, super::APPLICATION_ID)?;
    convert(
        &home.join("vault.index.db"),
        &database,
        super::INDEX_APPLICATION_ID,
    )?;
    convert(
        &home.join("vault.state.db"),
        &derive(key, home, true)?,
        crate::backup::state::STATE_APPLICATION_ID,
    )
}

pub(crate) fn key_for(path: &Path) -> Result<Option<DbKey>> {
    let Some(home) = path.parent() else {
        return Ok(None);
    };
    let Some(root) = home.parent() else {
        return Ok(None);
    };
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return Err(refused());
    };
    if !matches!(name, "vault.db" | "vault.state.db" | "vault.db.state.db") {
        return Ok(None);
    }
    let roots = ROOTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(key) = roots
        .get(root)
        .or_else(|| root.canonicalize().ok().and_then(|p| roots.get(&p)))
        .and_then(Weak::upgrade)
    else {
        if !Protection::can_initialize(root) {
            return Err(refused());
        }
        return Ok(None);
    };
    derive(&key, home, name.ends_with(".state.db")).map(Some)
}

fn derive(key: &DbKey, home: &Path, state: bool) -> Result<DbKey> {
    let mut hash = blake3::Hasher::new_keyed(&key.0);
    hash.update(b"centraid/local/sqlcipher/v1/");
    hash.update(home.file_name().ok_or_else(refused)?.as_encoded_bytes());
    if state {
        hash.update(b"/state");
    }
    Ok(DbKey(*hash.finalize().as_bytes()))
}

pub fn unlock_reader(db: &Connection, path: &Path) -> rusqlite::Result<()> {
    let key = key_for(path).map_err(|_| rusqlite::Error::InvalidQuery)?;
    apply_db_key_sqlite(db, key.as_ref().map(|k| &k.0))
}

pub fn conversion_pending(path: &Path) -> Result<bool> {
    if key_for(path)?.is_none() {
        return Ok(false);
    }
    for file in [
        path.to_owned(),
        super::index_file_path(path),
        path.with_extension("state.db"),
    ] {
        if file.try_exists()? && file.metadata()?.len() >= 16 && plaintext(&file)? {
            return Ok(true);
        }
    }
    Ok(false)
}

fn plaintext(path: &Path) -> Result<bool> {
    let mut header = [0; 16];
    File::open(path)?.read_exact(&mut header)?;
    Ok(&header == b"SQLite format 3\0")
}

pub fn unlock_search(db: &Connection, path: &Path) -> rusqlite::Result<()> {
    let key = key_for(path).map_err(|_| rusqlite::Error::InvalidQuery)?;
    let raw = key.as_ref().map(|k| &k.0);
    apply_db_key_sqlite(db, raw)?;
    let index = super::index_file_path(path)
        .to_string_lossy()
        .replace('%', "%25")
        .replace('?', "%3F")
        .replace('#', "%23");
    super::attach_index(db, &format!("file:{index}?mode=ro"), raw)
}

pub fn protect_restored(staged: &Path, destination: &Path) -> Result<bool> {
    if let Some(key) = key_for(destination)? {
        convert(staged, &key, super::APPLICATION_ID)?;
        convert(
            &super::index_file_path(staged),
            &key,
            super::INDEX_APPLICATION_ID,
        )?;
        return Ok(true);
    }
    Ok(false)
}

fn convert(path: &Path, key: &DbKey, app_id: i64) -> Result<()> {
    if !path.try_exists()? || fs::metadata(path)?.len() == 0 {
        return Ok(());
    }
    if !plaintext(path)? {
        return Ok(());
    }
    let tmp = path.with_added_extension("encrypting");
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    db.pragma_update(None, "wal_autocheckpoint", 0)?;
    let id: i64 = db.query_row("PRAGMA application_id", [], |r| r.get(0))?;
    if id != app_id {
        return Err(refused());
    }
    let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    super::remove_founding_leftovers(&tmp);
    File::create_new(&tmp)?;
    let mode: String = db.query_row("PRAGMA journal_mode=DELETE", [], |r| r.get(0))?;
    if mode != "delete" {
        return Err(refused());
    }
    let hex = Zeroizing::new(format_raw_hex_key(&key.0));
    db.execute(
        "ATTACH DATABASE ?1 AS sealed KEY ?2",
        [tmp.to_str().ok_or_else(refused)?, hex.as_str()],
    )?;
    db.query_row("SELECT sqlcipher_export('sealed')", [], |_| Ok(()))?;
    db.pragma_update(Some("sealed"), "application_id", id)?;
    db.pragma_update(Some("sealed"), "user_version", version)?;
    db.execute_batch("DETACH DATABASE sealed")?;
    db.close().map_err(|(_, e)| e)?;
    let checked = Connection::open_with_flags(&tmp, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    apply_db_key_sqlite(&checked, Some(&key.0))?;
    checked.pragma_update(None, "wal_autocheckpoint", 0)?;
    quick_check(&checked)?;
    checked.close().map_err(|(_, e)| e)?;
    sync_file(&tmp)?;
    fs::rename(tmp, path)?;
    sync_directory(path)
}
