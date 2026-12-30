//! What the iPhone's sealed copy holds, how the app writes it, and how the fill extension fills from it.
//! The file itself is [`centraid_vault::file::fill_copy`]'s.
//!
//! A name, an address and a username are sealed with the rest. Each password, code key and passkey key is
//! sealed once more on its own, so the extension opens the one that was chosen and no other.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use centraid_vault::commands::locker::addresses::{self, Address};
use centraid_vault::commands::locker::reads::{Fillable, LoginRef, PasskeyRef, SealedValue};
use centraid_vault::custody::locker_key;
use centraid_vault::file::fill_copy::{FillFolder, FillKey, SAID};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::backup::Backup;
use super::change::{self, Change, NewItem};
use super::source::{Opened, Source};
use super::{Allowed, Answer, Refusal, Slot, Standing};
use crate::error::Result;

const VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
struct Copied {
    v: u32,
    vault: String,
    /// What the rows it was made from came to, so an unchanged vault is not copied again.
    mark: String,
    logins: Vec<CopiedLogin>,
    passkeys: Vec<CopiedPasskey>,
}

#[derive(Serialize, Deserialize)]
struct CopiedLogin {
    item_id: String,
    title: String,
    version: i64,
    username: Option<String>,
    addresses: Vec<(String, Option<String>)>,
    password: Option<String>,
    code: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct CopiedPasskey {
    site: String,
    passkey: PasskeyRef,
    key: String,
}

/// What the copy says without its key: what may be filled, and how the vault's backup stands.
#[derive(Clone, Copy)]
pub(super) struct Head {
    pub allowed: Allowed,
    pub backup: Backup,
}

impl Head {
    fn bytes(self) -> [u8; SAID] {
        let mut bytes = [0; SAID];
        bytes[0] = self.allowed.said();
        bytes[1..].copy_from_slice(&self.backup.bytes());
        bytes
    }

    fn of(folder: &FillFolder) -> Option<Self> {
        folder.said().map(|said| Self {
            allowed: Allowed::heard(said[0]),
            backup: Backup::of(&said[1..]),
        })
    }

    fn serves_for(self, now: Self) -> bool {
        self.allowed == now.allowed && self.backup.serves_for(now.backup)
    }
}

const PASSWORD: &str = "password";
const CODE: &str = "code";
const PASSKEY: &str = "passkey";

fn cell(kind: &str, id: &str) -> String {
    format!("{kind}/{id}")
}

/// Make the copy say what `held` does, unless it does already.
///
/// # Errors
/// A full disk, or the cipher's refusal.
pub(super) fn write(
    folder: &FillFolder,
    key: &FillKey,
    vault: &str,
    head: Head,
    held: &Fillable,
    locker: &centraid_identity::LockerKey,
) -> Result<bool> {
    let allowed = head.allowed;
    let unwritten = |_| crate::error::CoreError::Invariant {
        context: "what Locker fills is not JSON".to_owned(),
    };
    let rows = Zeroizing::new(
        serde_json::to_vec(&(VERSION, vault, allowed.said(), held)).map_err(unwritten)?,
    );
    let mark = hex::encode(key.mark(&rows));
    if Head::of(folder).is_some_and(|said| said.serves_for(head))
        && read(folder, key).is_some_and(|now| now.mark == mark)
    {
        return Ok(false);
    }
    let again = |kind: &str, id: &str, sealed: &SealedValue| -> Result<String> {
        let plain = locker_key::decrypt_under_locker_key(
            locker.as_bytes(),
            &sealed.key_id,
            &sealed.row_id,
            &sealed.value,
        )
        .map(Zeroizing::new);
        // A damaged one is copied as damaged, so filling says so and offers nothing in its place.
        Ok(match plain {
            Ok(plain) => STANDARD.encode(key.seal(&cell(kind, id), plain.as_bytes())?),
            Err(_) => String::new(),
        })
    };
    let mut logins = Vec::new();
    for login in &held.logins {
        let password = login.password.as_ref().filter(|_| allowed.logins);
        let code = login.code.as_ref().filter(|_| allowed.codes);
        let username = login.username.as_ref().filter(|_| allowed.logins);
        if password.is_none() && code.is_none() && username.is_none() {
            continue;
        }
        logins.push(CopiedLogin {
            item_id: login.item_id.clone(),
            title: login.title.clone(),
            version: login.version,
            username: login.username.clone(),
            addresses: login.addresses.clone(),
            password: password
                .map(|sealed| again(PASSWORD, &login.item_id, sealed))
                .transpose()?,
            code: code
                .map(|sealed| again(CODE, &login.item_id, sealed))
                .transpose()?,
        });
    }
    let passkeys = held
        .passkeys
        .iter()
        .filter(|_| allowed.passkeys)
        .map(|one| {
            Ok(CopiedPasskey {
                site: one.site.clone(),
                passkey: one.passkey.clone(),
                key: again(PASSKEY, &one.passkey.passkey_id, &one.key)?,
            })
        })
        .collect::<Result<_>>()?;
    let copied = Copied {
        v: VERSION,
        vault: vault.to_owned(),
        mark,
        logins,
        passkeys,
    };
    let plain = Zeroizing::new(serde_json::to_vec(&copied).map_err(unwritten)?);
    folder.write_copy(key, &head.bytes(), &plain)?;
    Ok(true)
}

fn read(folder: &FillFolder, key: &FillKey) -> Option<Copied> {
    serde_json::from_slice::<Copied>(&folder.read_copy(key)?)
        .ok()
        .filter(|copied| copied.v == VERSION)
}

/// The copy as the fill extension holds it. It writes no vault and no copy: what the member keeps is left
/// beside it for the app.
pub struct InCopy {
    folder: FillFolder,
    key: Mutex<Option<FillKey>>,
    slot: Slot,
}

impl InCopy {
    #[must_use]
    pub fn at(folder: impl Into<PathBuf>) -> Arc<Self> {
        Arc::new(Self {
            folder: FillFolder::at(folder),
            key: Mutex::default(),
            slot: Slot::default(),
        })
    }

    /// Take the copy's key, which the phone gives only once it knew its owner, for the ask in hand. Bytes
    /// that are no key count as none.
    pub fn take_key(&self, key: &[u8]) {
        *self.key.lock().unwrap_or_else(PoisonError::into_inner) = FillKey::of(key);
    }
}

impl Source for InCopy {
    fn slot(&self) -> &Slot {
        &self.slot
    }

    fn now_ms(&self) -> i64 {
        centraid_vault::Clock::now_ms(&centraid_vault::clock::SystemClock)
    }

    fn allowed(&self) -> Allowed {
        Head::of(&self.folder).map_or(Allowed::NOTHING, |head| head.allowed)
    }

    fn backup(&self) -> Option<Backup> {
        Some(Head::of(&self.folder).map_or(Backup::Off, |head| head.backup.at(self.now_ms())))
    }

    fn standing(&self) -> Standing {
        if self.folder.said().is_some() {
            Standing::Ready
        } else {
            Standing::NotReady
        }
    }

    fn open(&self) -> Answer<Arc<dyn Opened>> {
        let key = self
            .key
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
            .ok_or(Refusal::NotReady)?;
        let copied = read(&self.folder, &key).ok_or(Refusal::NotReady)?;
        let waiting = change::waiting(&self.folder, &key, &copied.vault)?
            .into_iter()
            .filter_map(|(_, change)| change)
            .collect();
        Ok(Arc::new(OpenCopy {
            folder: self.folder.clone(),
            key,
            copied,
            waiting,
        }))
    }

    fn refused(&self, at: &str) -> Answer<u32> {
        Ok(locker_key::count_failed_unlock(
            &self.folder.refusals(),
            at,
        )?)
    }

    fn refusals(&self) -> Result<(u32, Option<String>)> {
        Ok(locker_key::read_failed_unlocks(&self.folder.refusals())?)
    }
}

/// The copy and what was left beside it since, which is as true as what the copy holds.
struct OpenCopy {
    folder: FillFolder,
    key: FillKey,
    copied: Copied,
    waiting: Vec<Change>,
}

impl OpenCopy {
    fn login(&self, item_id: &str) -> Option<&CopiedLogin> {
        self.copied
            .logins
            .iter()
            .find(|login| login.item_id == item_id)
    }

    /// The items left and not written yet. A password left for an item that changed since is one: the app
    /// will keep it as a login of its own, never over the newer one.
    fn new_items(&self) -> impl Iterator<Item = &NewItem> {
        self.waiting.iter().filter_map(|change| match change {
            Change::Login { item } => Some(item),
            Change::Password {
                item_id,
                rev,
                otherwise,
                ..
            } if self
                .login(item_id)
                .is_none_or(|login| login.version != *rev) =>
            {
                Some(otherwise)
            }
            Change::Passkey {
                onto, otherwise, ..
            } if onto.as_deref().and_then(|id| self.login(id)).is_none() => Some(otherwise),
            _ => None,
        })
    }

    fn plain(&self, kind: &str, id: &str, sealed: &str) -> Answer<Zeroizing<String>> {
        STANDARD
            .decode(sealed)
            .ok()
            .and_then(|sealed| self.key.open(&cell(kind, id), &sealed))
            .and_then(|plain| String::from_utf8(plain.to_vec()).ok())
            .map(Zeroizing::new)
            .ok_or(Refusal::Damaged)
    }
}

impl Opened for OpenCopy {
    fn logins(&self) -> Answer<Vec<LoginRef>> {
        let kept = self.copied.logins.iter().map(|login| LoginRef {
            item_id: login.item_id.clone(),
            title: login.title.clone(),
            username: login.username.clone(),
            address: login.addresses.first().map(|(address, _)| address.clone()),
            has_password: login.password.is_some(),
            has_code: login.code.is_some(),
        });
        let new = self.new_items().map(|item| LoginRef {
            item_id: item.item_id.clone(),
            title: item.title.clone(),
            username: Some(item.username.clone()),
            address: Some(item.address.clone()),
            has_password: item.password.is_some(),
            has_code: false,
        });
        Ok(kept.chain(new).collect())
    }

    fn at(&self, asked: &Address) -> Answer<BTreeSet<String>> {
        let kept = self.copied.logins.iter().filter(|login| {
            login
                .addresses
                .iter()
                .any(|(saved, mode)| addresses::matches(saved, mode.as_deref(), asked))
        });
        let new = self
            .new_items()
            .filter(|item| addresses::matches(&item.address, None, asked));
        Ok(kept
            .map(|login| login.item_id.clone())
            .chain(new.map(|item| item.item_id.clone()))
            .collect())
    }

    fn version(&self, item_id: &str) -> Answer<i64> {
        Ok(self.login(item_id).map_or(0, |login| login.version))
    }

    fn passkeys(&self, site: &str) -> Answer<Vec<PasskeyRef>> {
        let mut found: Vec<PasskeyRef> = self
            .copied
            .passkeys
            .iter()
            .filter(|one| one.site == site)
            .map(|one| one.passkey.clone())
            .collect();
        for change in &self.waiting {
            match change {
                Change::Passkey {
                    onto,
                    otherwise,
                    passkey,
                } if passkey.site == site => found.push(PasskeyRef {
                    passkey_id: passkey.passkey_id.clone(),
                    item_id: onto.clone().unwrap_or_else(|| otherwise.item_id.clone()),
                    rp_name: Some(passkey.site_name.clone()),
                    credential_id: Some(passkey.credential_id.clone()),
                    user_handle: Some(passkey.user_handle.clone()),
                    user_name: Some(passkey.user_name.clone()),
                    display_name: Some(passkey.display_name.clone()),
                    last_used_at: None,
                    changed_ms: i64::MAX,
                }),
                Change::Used {
                    passkey_id: Some(used),
                    at,
                    ..
                } => {
                    if let Some(passkey) = found.iter_mut().find(|one| one.passkey_id == *used) {
                        passkey.last_used_at = Some(at.clone());
                    }
                }
                _ => {}
            }
        }
        Ok(found)
    }

    fn password(&self, item_id: &str) -> Answer<Option<Zeroizing<String>>> {
        if let Some(item) = self.new_items().find(|item| item.item_id == item_id) {
            return Ok(item.password.as_ref().map(change::Secret::plain));
        }
        let Some(login) = self.login(item_id) else {
            return Ok(None);
        };
        let left = self.waiting.iter().rev().find_map(|change| match change {
            Change::Password {
                item_id: changed,
                rev,
                password,
                ..
            } if changed == item_id && *rev == login.version => Some(password.plain()),
            _ => None,
        });
        match (left, &login.password) {
            (Some(left), _) => Ok(Some(left)),
            (None, Some(sealed)) => self.plain(PASSWORD, item_id, sealed).map(Some),
            (None, None) => Ok(None),
        }
    }

    fn code_seed(&self, item_id: &str) -> Answer<Option<Zeroizing<String>>> {
        self.login(item_id)
            .and_then(|login| login.code.as_deref())
            .map(|sealed| self.plain(CODE, item_id, sealed))
            .transpose()
    }

    fn passkey_key(&self, passkey: &PasskeyRef) -> Answer<Zeroizing<String>> {
        let left = self.waiting.iter().find_map(|change| match change {
            Change::Passkey { passkey: left, .. } if left.passkey_id == passkey.passkey_id => {
                Some(left.key.plain())
            }
            _ => None,
        });
        if let Some(left) = left {
            return Ok(left);
        }
        let held = self
            .copied
            .passkeys
            .iter()
            .find(|one| one.passkey.passkey_id == passkey.passkey_id)
            .ok_or(Refusal::Damaged)?;
        self.plain(PASSKEY, &passkey.passkey_id, &held.key)
    }

    /// iOS refuses a sign-in that does not say so, and a passkey is made here only while it is about to be true.
    fn backed_up(&self, _: &PasskeyRef) -> bool {
        true
    }

    fn keep(&self, change: Change) -> Answer<()> {
        change::leave(&self.folder, &self.key, &self.copied.vault, change)
    }
}
