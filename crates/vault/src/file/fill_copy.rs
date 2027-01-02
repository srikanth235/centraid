//! THE COPY LOCKER FILLS FROM (#1301): a folder the iPhone's app and its fill extension share, with one
//! sealed copy of what can be filled and the changes the extension left for the app.
//!
//! The extension never opens the vault. The copy is one file, replaced whole by a rename, so a reader finds
//! all of it or none. It goes before a commit that changes what it holds ([`FillWatch`]) and is written
//! again after, so a process that dies between the two leaves no copy and never an old password.
//!
//! Everything is sealed under a key of its own, which only this phone's keychain holds, and bound to its
//! place: a secret cannot be moved to another login, nor a change passed off as another.

use std::path::{Path, PathBuf};

use chacha20poly1305::aead::{Aead, Payload};
use chacha20poly1305::{KeyInit, XChaCha20Poly1305};
use rusqlite::Connection;
use zeroize::Zeroizing;

use super::{Result, VaultError, sync_directory, sync_file};

const NONCE_BYTES: usize = 24;
const MARK: &[u8; 5] = b"CFIL\x01";
const COPY: &str = "copy";
const HALF: &str = "half";
const CHANGE: &str = "change";
const WAITING: &str = "waiting";
const SPENT: &str = "spent";

/// How many bytes a copy says without its key. What they mean is its writer's.
pub const SAID: usize = 18;

const HEADER: usize = MARK.len() + SAID + NONCE_BYTES;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct CopyVersion {
    pub said: [u8; SAID],
    nonce: [u8; NONCE_BYTES],
    size: u64,
}

impl CopyVersion {
    fn from_bytes(bytes: &[u8], size: u64) -> Option<Self> {
        let (said, sealed) = bytes.strip_prefix(MARK)?.split_first_chunk()?;
        Some(Self {
            said: *said,
            nonce: *sealed.first_chunk()?,
            size,
        })
    }
}

/// More than a member can make between two openings of the app, and few enough to read at once.
pub const MOST_WAITING: usize = 500;

/// Told around every commit that changes what Locker can fill.
pub trait FillWatch: Send + Sync {
    /// Whether there is a copy to look after at all.
    fn watches(&self) -> bool;

    /// The commit is about to land: the copy is no longer true.
    ///
    /// # Errors
    /// The copy could not be removed. The commit is refused then.
    fn changing(&self) -> Result<()>;

    /// The commit landed, or was rolled back.
    fn settled(&self, connection: &Connection);
}

pub struct FillKey(Zeroizing<[u8; 32]>);

impl Clone for FillKey {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl FillKey {
    #[must_use]
    pub fn of(bytes: &[u8]) -> Option<Self> {
        <[u8; 32]>::try_from(bytes)
            .ok()
            .map(|key| Self(Zeroizing::new(key)))
    }

    /// Seal `plain` for the one place `name` says.
    ///
    /// # Errors
    /// The cipher's refusal.
    pub fn seal(&self, name: &str, plain: &[u8]) -> Result<Vec<u8>> {
        let nonce = crate::custody::random_bytes::<NONCE_BYTES>();
        let mut sealed = nonce.to_vec();
        sealed.extend(
            XChaCha20Poly1305::new((&*self.0).into())
                .encrypt(
                    (&nonce).into(),
                    Payload {
                        msg: plain,
                        aad: name.as_bytes(),
                    },
                )
                .map_err(|_| VaultError::Invariant {
                    context: "what is filled could not be sealed".to_owned(),
                })?,
        );
        Ok(sealed)
    }

    /// `None` when it is damaged, was sealed under another key or for another place.
    #[must_use]
    pub fn open(&self, name: &str, sealed: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
        let (nonce, ct) = sealed.split_at_checked(NONCE_BYTES)?;
        let nonce = <&[u8; NONCE_BYTES]>::try_from(nonce).ok()?;
        XChaCha20Poly1305::new((&*self.0).into())
            .decrypt(
                nonce.into(),
                Payload {
                    msg: ct,
                    aad: name.as_bytes(),
                },
            )
            .ok()
            .map(Zeroizing::new)
    }

    /// One way: it tells this key from another and gives neither away.
    #[must_use]
    pub fn mark(&self, of: &[u8]) -> [u8; 32] {
        *blake3::keyed_hash(&self.0, of).as_bytes()
    }
}

/// One change in the folder, by its id, a UUIDv7, so the ids sort in the order they were left.
pub struct Waiting {
    pub id: String,
    /// `None` when the file is damaged or was sealed under another key: it is kept, never guessed at.
    pub bytes: Option<Zeroizing<Vec<u8>>>,
}

#[derive(Clone)]
pub struct FillFolder(PathBuf);

impl FillFolder {
    #[must_use]
    pub fn at(path: impl Into<PathBuf>) -> Self {
        Self(path.into())
    }

    /// Where refused owner checks are counted while the app is not there to count them.
    #[must_use]
    pub fn refusals(&self) -> PathBuf {
        self.0.join(COPY)
    }

    fn copy(&self) -> PathBuf {
        self.0.join(COPY)
    }

    fn waiting_of(&self, vault: &str) -> PathBuf {
        self.0.join(WAITING).join(vault)
    }

    fn change(&self, vault: &str, id: &str) -> Result<PathBuf> {
        let plain = |text: &str| {
            !text.is_empty() && text.bytes().all(|b| b == b'-' || b.is_ascii_hexdigit())
        };
        if plain(vault) && id.len() == 36 && plain(id) {
            Ok(self.waiting_of(vault).join(id).with_extension(CHANGE))
        } else {
            Err(VaultError::Invariant {
                context: "a change is kept under its vault and a UUID".to_owned(),
            })
        }
    }

    /// Take the copy away. It is gone from the disk when this returns.
    ///
    /// # Errors
    /// A file that cannot be removed.
    pub fn remove_copy(&self) -> Result<()> {
        remove(&self.copy())
    }

    /// Put a whole new copy in place. `said` can be read without the key; `sealed` cannot.
    ///
    /// # Errors
    /// A full disk, or the cipher's refusal. The copy before stays then.
    pub fn write_copy(&self, key: &FillKey, said: &[u8; SAID], plain: &[u8]) -> Result<()> {
        let mut bytes = MARK.to_vec();
        bytes.extend(said);
        bytes.extend(key.seal(&copy_name(said), plain)?);
        put(&self.copy(), &bytes)
    }

    /// What the copy says without its key. `None` when there is none that can be read.
    #[must_use]
    pub fn said(&self) -> Option<[u8; SAID]> {
        Some(self.version()?.said)
    }

    #[must_use]
    pub fn version(&self) -> Option<CopyVersion> {
        use std::io::Read as _;
        let mut file = std::fs::File::open(self.copy()).ok()?;
        let mut head = [0; HEADER];
        file.read_exact(&mut head).ok()?;
        CopyVersion::from_bytes(&head, file.metadata().ok()?.len())
    }

    /// The copy. `None` when it is missing, cut short, damaged, or not this key's.
    #[must_use]
    pub fn read_copy(&self, key: &FillKey) -> Option<Zeroizing<Vec<u8>>> {
        self.read_version(key, None)
    }

    #[must_use]
    pub fn read_version(
        &self,
        key: &FillKey,
        expected: Option<CopyVersion>,
    ) -> Option<Zeroizing<Vec<u8>>> {
        let bytes = std::fs::read(self.copy()).ok()?;
        let version = CopyVersion::from_bytes(&bytes, bytes.len() as u64)?;
        if expected.is_some_and(|wanted| wanted != version) {
            return None;
        }
        key.open(&copy_name(&version.said), &bytes[MARK.len() + SAID..])
    }

    /// Keep one change for the app. It is on disk, and the folder with it, when this returns.
    ///
    /// # Errors
    /// A full folder or a full disk.
    pub fn leave(&self, key: &FillKey, vault: &str, id: &str, plain: &[u8]) -> Result<()> {
        let file = self.change(vault, id)?;
        if self.names(vault)?.len() >= MOST_WAITING {
            return Err(VaultError::Invariant {
                context: "too many changes wait for the app".to_owned(),
            });
        }
        put(&file, &key.seal(&change_name(vault, id), plain)?)?;
        sync_directory(&self.waiting_of(vault))?;
        sync_directory(&self.0.join(WAITING))
    }

    /// Every change left for a vault, oldest first. A file a killed process had not finished is not one.
    ///
    /// # Errors
    /// A folder that cannot be read.
    pub fn waiting(&self, key: &FillKey, vault: &str) -> Result<Vec<Waiting>> {
        self.names(vault)?
            .into_iter()
            .map(|id| {
                let sealed = std::fs::read(self.change(vault, &id)?)?;
                let bytes = key.open(&change_name(vault, &id), &sealed);
                Ok(Waiting { id, bytes })
            })
            .collect()
    }

    /// How many changes wait for a vault.
    ///
    /// # Errors
    /// A folder that cannot be read.
    pub fn count(&self, vault: &str) -> Result<usize> {
        Ok(self.names(vault)?.len())
    }

    /// Remove a change the app has written.
    ///
    /// # Errors
    /// A file that cannot be removed.
    pub fn written(&self, vault: &str, id: &str) -> Result<()> {
        remove(&self.change(vault, id)?)
    }

    /// Remove what waits for a vault that is erased.
    ///
    /// # Errors
    /// A folder that cannot be removed.
    pub fn forget(&self, vault: &str) -> Result<()> {
        gone(std::fs::remove_dir_all(self.waiting_of(vault)))
    }

    /// Remove everything, and leave the folder.
    ///
    /// # Errors
    /// A file or folder that cannot be removed.
    pub fn clear(&self) -> Result<()> {
        let entries = match std::fs::read_dir(&self.0) {
            Ok(entries) => entries,
            Err(error) => return gone(Err(error)),
        };
        for entry in entries {
            let path = entry?.path();
            if path.is_dir() {
                gone(std::fs::remove_dir_all(&path))?;
            } else if path.file_name().is_none_or(|name| name != SPENT) {
                gone(std::fs::remove_file(&path))?;
            }
        }
        sync_directory(&self.copy())
    }

    /// Never seal under this key again: what it opened belonged to a vault that is erased. `None` is the
    /// key that is said next.
    ///
    /// # Errors
    /// The note cannot be written.
    pub fn spend(&self, key: Option<&FillKey>) -> Result<()> {
        let mark = key.map_or([0; 32], |key| key.mark(SPENT.as_bytes()));
        put(&self.0.join(SPENT), &mark)
    }

    /// # Errors
    /// The note cannot be written.
    pub fn spent(&self, key: &FillKey) -> Result<bool> {
        let kept = std::fs::read(self.0.join(SPENT)).unwrap_or_default();
        if kept == [0; 32] {
            self.spend(Some(key))?;
            return Ok(true);
        }
        Ok(kept == key.mark(SPENT.as_bytes()))
    }

    fn names(&self, vault: &str) -> Result<Vec<String>> {
        let entries = match std::fs::read_dir(self.waiting_of(vault)) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error.into()),
        };
        let mut names = Vec::new();
        for entry in entries {
            let path = entry?.path();
            if path.extension().is_some_and(|ending| ending == CHANGE)
                && let Some(id) = path.file_stem().and_then(|stem| stem.to_str())
                && self.change(vault, id).is_ok()
            {
                names.push(id.to_owned());
            }
        }
        names.sort();
        Ok(names)
    }
}

fn copy_name(said: &[u8; SAID]) -> String {
    format!("copy/{}", hex::encode(said))
}

fn change_name(vault: &str, id: &str) -> String {
    format!("change/{vault}/{id}")
}

fn put(file: &Path, bytes: &[u8]) -> Result<()> {
    let half = file.with_extension(HALF);
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)?;
    }
    std::fs::write(&half, bytes)?;
    sync_file(&half)?;
    std::fs::rename(&half, file)?;
    sync_directory(file)
}

fn remove(file: &Path) -> Result<()> {
    match std::fs::remove_file(file) {
        Ok(()) => sync_directory(file),
        Err(error) => gone(Err(error)),
    }
}

fn gone(removed: std::io::Result<()>) -> Result<()> {
    match removed {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VAULT: &str = "ab12";
    const FIRST: &str = "019a1111-1111-7111-8111-111111111111";
    const SECOND: &str = "019a2222-2222-7222-8222-222222222222";

    fn folder() -> (tempfile::TempDir, FillFolder, FillKey) {
        let root = tempfile::tempdir().expect("a folder");
        let folder = FillFolder::at(root.path());
        (root, folder, FillKey::of(&[7; 32]).expect("a key"))
    }

    fn read(folder: &FillFolder, key: &FillKey) -> Vec<(String, Option<Vec<u8>>)> {
        folder
            .waiting(key, VAULT)
            .expect("reads")
            .into_iter()
            .map(|one| (one.id, one.bytes.map(|bytes| bytes.to_vec())))
            .collect()
    }

    #[test]
    fn a_copy_is_whole_or_it_is_not_there() {
        let (_root, folder, key) = folder();
        assert!(folder.read_copy(&key).is_none() && folder.said().is_none());
        folder
            .write_copy(&key, &[5; SAID], b"harbour-rail.example")
            .expect("written");
        assert_eq!(folder.said(), Some([5; SAID]));
        assert_eq!(
            folder.read_copy(&key).expect("reads").as_slice(),
            b"harbour-rail.example"
        );
        let whole = std::fs::read(folder.copy()).expect("reads");
        assert!(!whole.windows(7).any(|part| part == b"harbour"));
        let other = FillKey::of(&[8; 32]).expect("a key");
        assert!(folder.read_copy(&other).is_none());
        for cut in 0..whole.len() {
            std::fs::write(folder.copy(), &whole[..cut]).expect("writes");
            assert!(folder.read_copy(&key).is_none(), "cut at {cut}");
        }
        for at in 0..whole.len() {
            let mut damaged = whole.clone();
            damaged[at] ^= 1;
            std::fs::write(folder.copy(), damaged).expect("writes");
            assert!(folder.read_copy(&key).is_none(), "damaged at {at}");
        }
        folder.remove_copy().expect("removed");
        folder.remove_copy().expect("removing it again is nothing");
        assert!(folder.said().is_none());
    }

    #[test]
    fn a_check_that_started_on_one_copy_cannot_open_its_replacement() {
        let (_root, folder, key) = folder();
        folder.write_copy(&key, &[1; SAID], b"left").expect("first");
        let first = folder.version().expect("first header");
        assert!(folder.read_version(&key, Some(first)).is_some());
        folder.remove_copy().expect("retire");
        assert!(folder.read_version(&key, Some(first)).is_none());
        folder.write_copy(&key, &[1; SAID], b"next").expect("next");
        assert!(folder.read_version(&key, Some(first)).is_none());
        let next = folder.version().expect("next header");
        assert!(folder.read_version(&key, Some(next)).is_some());
    }

    #[test]
    fn a_secret_opens_only_for_its_own_place() {
        let (_root, _, key) = folder();
        let sealed = key.seal("password/one", b"hunter").expect("sealed");
        assert!(key.open("password/two", &sealed).is_none());
        assert_eq!(
            key.open("password/one", &sealed).expect("opens").as_slice(),
            b"hunter"
        );
    }

    #[test]
    fn changes_are_kept_in_order_until_they_are_written_and_bound_to_their_name() {
        let (_root, folder, key) = folder();
        assert!(read(&folder, &key).is_empty());
        folder.leave(&key, VAULT, SECOND, b"second").expect("kept");
        folder.leave(&key, VAULT, FIRST, b"first").expect("kept");
        let half = folder.waiting_of(VAULT).join("019a.half");
        std::fs::write(half, b"cut short").expect("writes");
        assert_eq!(
            read(&folder, &key),
            [
                (FIRST.to_owned(), Some(b"first".to_vec())),
                (SECOND.to_owned(), Some(b"second".to_vec())),
            ]
        );
        let file = |id: &str| folder.change(VAULT, id).expect("a name");
        std::fs::copy(file(FIRST), file(SECOND)).expect("copies");
        assert_eq!(read(&folder, &key)[1].1, None);
        folder.written(VAULT, FIRST).expect("removed");
        folder
            .written(VAULT, FIRST)
            .expect("removing it again is nothing");
        assert_eq!(folder.count(VAULT).expect("counted"), 1);
        assert!(folder.leave(&key, VAULT, "../vault", b"x").is_err());
        assert!(folder.leave(&key, "../vault", FIRST, b"x").is_err());
        folder.forget(VAULT).expect("forgotten");
        assert!(read(&folder, &key).is_empty());
    }

    #[test]
    fn a_full_folder_refuses_another_and_loses_none() {
        let (_root, folder, key) = folder();
        std::fs::create_dir_all(folder.waiting_of(VAULT)).expect("a folder");
        for n in 0..MOST_WAITING {
            let id = format!("019a1111-1111-7111-8111-{n:012}");
            std::fs::write(folder.change(VAULT, &id).expect("a name"), b"x").expect("writes");
        }
        assert!(folder.leave(&key, VAULT, SECOND, b"one more").is_err());
        assert_eq!(folder.count(VAULT).expect("counted"), MOST_WAITING);
    }

    #[test]
    fn clearing_leaves_only_the_note_of_a_spent_key() {
        let (root, folder, key) = folder();
        folder
            .write_copy(&key, &[7; SAID], b"copy")
            .expect("written");
        folder.leave(&key, VAULT, FIRST, b"first").expect("kept");
        folder.spend(None).expect("noted");
        folder.clear().expect("cleared");
        let left: Vec<_> = std::fs::read_dir(root.path())
            .expect("reads")
            .map(|entry| entry.expect("an entry").file_name())
            .collect();
        assert_eq!(left, [SPENT]);
        assert!(folder.spent(&key).expect("reads"));
        assert!(folder.spent(&key).expect("reads"));
        let next = FillKey::of(&[8; 32]).expect("a key");
        assert!(!folder.spent(&next).expect("reads"));
    }
}
