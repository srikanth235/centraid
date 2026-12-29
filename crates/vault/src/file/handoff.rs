//! What another process of this phone leaves for the app to write (#1301). Such a process opens the
//! vault read-only and puts each change here, one file to a change, in a folder beside the vault. The
//! app writes them through the core when it opens or comes forward, oldest first, and then removes them.
//!
//! A file is as protected as the vault: sealed under the phone's storage key when the vault is, and
//! bound to its own name, so one cannot be read or passed off as another.

use std::path::{Path, PathBuf};

use chacha20poly1305::aead::{Aead, Payload};
use chacha20poly1305::{KeyInit, XChaCha20Poly1305};
use zeroize::Zeroizing;

use super::{Result, VaultError, protection, sync_directory, sync_file};

const NONCE_BYTES: usize = 24;
const ENDING: &str = "change";

/// More than a member can make between two openings of the app, and few enough to read at once.
pub const MOST_WAITING: usize = 500;

/// One change in the folder, by its id, a UUIDv7, so the ids sort in the order they were left.
pub struct Waiting {
    pub id: String,
    /// `None` when the file is damaged or was sealed under another key: it is kept, never guessed at.
    pub bytes: Option<Zeroizing<Vec<u8>>>,
}

fn folder(vault: &Path) -> PathBuf {
    let mut name = vault.file_name().unwrap_or_default().to_os_string();
    name.push(".handoff");
    vault.with_file_name(name)
}

fn is_uuid(id: &str) -> bool {
    id.len() == 36
        && id
            .bytes()
            .all(|b| b == b'-' || (b.is_ascii_hexdigit() && !b.is_ascii_uppercase()))
}

fn file_of(vault: &Path, id: &str) -> Result<PathBuf> {
    if !is_uuid(id) {
        return Err(VaultError::Invariant {
            context: "a change is kept under a UUID".to_owned(),
        });
    }
    Ok(folder(vault).join(id).with_extension(ENDING))
}

/// Keep one change. It is on disk, and the folder with it, when this returns.
///
/// # Errors
/// A full folder, a full disk, or storage that is not open.
pub fn leave(vault: &Path, id: &str, bytes: &[u8]) -> Result<()> {
    let file = file_of(vault, id)?;
    let sealed = match protection::handoff_key(vault)? {
        Some(key) => {
            let nonce = crate::custody::random_bytes::<NONCE_BYTES>();
            let mut sealed = nonce.to_vec();
            sealed.extend(
                XChaCha20Poly1305::new((&key.0).into())
                    .encrypt(
                        (&nonce).into(),
                        Payload {
                            msg: bytes,
                            aad: id.as_bytes(),
                        },
                    )
                    .map_err(|_| refused())?,
            );
            Zeroizing::new(sealed)
        }
        None => Zeroizing::new(bytes.to_vec()),
    };
    std::fs::create_dir_all(folder(vault))?;
    if names(vault)?.len() >= MOST_WAITING {
        return Err(VaultError::Invariant {
            context: "too many changes wait for the app".to_owned(),
        });
    }
    let half = file.with_extension("half");
    std::fs::write(&half, &*sealed)?;
    sync_file(&half)?;
    std::fs::rename(&half, &file)?;
    sync_directory(&file)?;
    sync_directory(&folder(vault))?;
    Ok(())
}

/// Every change left, oldest first. A file a killed process had not finished is not one.
///
/// # Errors
/// A folder that cannot be read, or storage that is not open.
pub fn waiting(vault: &Path) -> Result<Vec<Waiting>> {
    let names = names(vault)?;
    if names.is_empty() {
        return Ok(Vec::new());
    }
    let key = protection::handoff_key(vault)?;
    names
        .into_iter()
        .map(|id| {
            let sealed = std::fs::read(file_of(vault, &id)?)?;
            let bytes = match &key {
                Some(key) => sealed
                    .split_at_checked(NONCE_BYTES)
                    .and_then(|(nonce, ct)| {
                        let nonce = <&[u8; NONCE_BYTES]>::try_from(nonce).ok()?;
                        XChaCha20Poly1305::new((&key.0).into())
                            .decrypt(
                                nonce.into(),
                                Payload {
                                    msg: ct,
                                    aad: id.as_bytes(),
                                },
                            )
                            .ok()
                    }),
                None => Some(sealed),
            };
            Ok(Waiting {
                id,
                bytes: bytes.map(Zeroizing::new),
            })
        })
        .collect()
}

/// Remove a change the app has written.
///
/// # Errors
/// A file that cannot be removed.
pub fn written(vault: &Path, id: &str) -> Result<()> {
    match std::fs::remove_file(file_of(vault, id)?) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
        _ => Ok(()),
    }
}

fn names(vault: &Path) -> Result<Vec<String>> {
    let entries = match std::fs::read_dir(folder(vault)) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    };
    let mut names = Vec::new();
    for entry in entries {
        let path = entry?.path();
        if path.extension().is_some_and(|ending| ending == ENDING)
            && let Some(id) = path.file_stem().and_then(|stem| stem.to_str())
            && is_uuid(id)
        {
            names.push(id.to_owned());
        }
    }
    names.sort();
    Ok(names)
}

fn refused() -> VaultError {
    VaultError::Invariant {
        context: "a change could not be kept for the app".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIRST: &str = "019a1111-1111-7111-8111-111111111111";
    const SECOND: &str = "019a2222-2222-7222-8222-222222222222";

    fn home(root: &Path) -> PathBuf {
        let home = root.join("vault-0");
        std::fs::create_dir_all(&home).expect("a home");
        home.join("vault.db")
    }

    fn read(vault: &Path) -> Vec<(String, Option<Vec<u8>>)> {
        waiting(vault)
            .expect("reads")
            .into_iter()
            .map(|one| (one.id, one.bytes.map(|bytes| bytes.to_vec())))
            .collect()
    }

    #[test]
    fn changes_are_kept_in_order_until_they_are_written() {
        let root = tempfile::tempdir().expect("a folder");
        let vault = home(root.path());
        assert!(read(&vault).is_empty());
        leave(&vault, SECOND, b"second").expect("kept");
        leave(&vault, FIRST, b"first").expect("kept");
        std::fs::write(folder(&vault).join("019a.half"), b"cut short").expect("writes");
        assert_eq!(
            read(&vault),
            [
                (FIRST.to_owned(), Some(b"first".to_vec())),
                (SECOND.to_owned(), Some(b"second".to_vec())),
            ]
        );
        written(&vault, FIRST).expect("removed");
        written(&vault, FIRST).expect("removing it again changes nothing");
        assert_eq!(read(&vault).len(), 1);
        assert!(leave(&vault, "../vault", b"x").is_err());
    }

    #[test]
    fn a_change_is_sealed_like_the_vault_and_bound_to_its_own_name() {
        let root = tempfile::tempdir().expect("a folder");
        let vault = home(root.path());
        let open = protection::Protection::mount(root.path(), [7; 32]).expect("mounts");
        leave(&vault, FIRST, b"harbour-rail.example").expect("kept");
        let file = file_of(&vault, FIRST).expect("a name");
        let kept = std::fs::read(&file).expect("reads");
        assert!(!kept.windows(7).any(|part| part == b"harbour"));
        assert_eq!(
            read(&vault)[0].1.as_deref(),
            Some(&b"harbour-rail.example"[..])
        );

        std::fs::copy(&file, file_of(&vault, SECOND).expect("a name")).expect("copies");
        assert_eq!(read(&vault)[1].1, None);
        let mut damaged = kept;
        *damaged.last_mut().expect("bytes") ^= 1;
        std::fs::write(&file, damaged).expect("writes");
        assert_eq!(read(&vault)[0].1, None);
        drop(open);
        assert!(
            waiting(&vault).is_err(),
            "a phone that has not opened its storage reads none"
        );
    }

    #[test]
    fn a_full_folder_refuses_another_and_loses_none() {
        let root = tempfile::tempdir().expect("a folder");
        let vault = home(root.path());
        std::fs::create_dir_all(folder(&vault)).expect("a folder");
        for n in 0..MOST_WAITING {
            let id = format!("019a1111-1111-7111-8111-{n:012}");
            std::fs::write(file_of(&vault, &id).expect("a name"), b"x").expect("writes");
        }
        assert!(leave(&vault, SECOND, b"one more").is_err());
        assert_eq!(waiting(&vault).expect("reads").len(), MOST_WAITING);
    }
}
