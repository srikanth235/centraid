//! Where the desk's answers come from: the vault in the app ([`InVault`]), or the sealed copy in the
//! iPhone's fill extension ([`super::copy::InCopy`]). What Locker holds is reached only through
//! [`Opened`], which exists only once the owner was checked.

use std::collections::BTreeSet;
use std::sync::{Arc, PoisonError};

use centraid_api_proto::core_v1 as wire;
use centraid_vault::commands::locker::addresses::Address;
use centraid_vault::commands::locker::field_id_of;
use centraid_vault::commands::locker::reads::{self, LoginRef, PasskeyRef};
use centraid_vault::custody::locker_key;
use centraid_vault::file::fill_copy::{CopyVersion, FillKey};
use centraid_vault::rusqlite::Connection;
use zeroize::Zeroizing;

use super::backup::Backup;
use super::change::{self, Change};
use super::{ALLOWED_KEY, Allowed, Answer, Refusal, Slot, Standing, new_id};
use crate::error::{CoreError, Result};
use crate::handle::{Handle, HandleState};

pub(super) trait Source: Send + Sync {
    fn slot(&self) -> &Slot;
    fn now_ms(&self) -> i64;
    fn settings(&self) -> (Allowed, Option<CopyVersion>);
    fn fills_codes(&self) -> bool;

    fn standing(&self) -> Standing {
        Standing::Ready
    }

    /// How the vault's backup stands, on a phone where a passkey has to say that it is backed up. `None` on
    /// one that takes the truth.
    fn backup(&self) -> Option<Backup> {
        None
    }

    /// The phone knew its owner.
    ///
    /// # Errors
    /// Nothing can be read here.
    fn open(&self, permit: Option<(CopyVersion, FillKey)>) -> Answer<Arc<dyn Opened>>;

    /// # Errors
    /// The count could not be written.
    fn refused(&self, at: &str) -> Answer<u32>;

    /// # Errors
    /// The count could not be read.
    fn refusals(&self) -> Result<(u32, Option<String>)>;
}

/// Locker, for as long as one ask is open.
pub(super) trait Opened: Send + Sync {
    fn logins(&self) -> Answer<Vec<LoginRef>>;
    /// The ids of the items kept for an address.
    fn at(&self, address: &Address) -> Answer<BTreeSet<String>>;
    fn version(&self, item_id: &str) -> Answer<i64>;
    fn passkeys(&self, site: &str) -> Answer<Vec<PasskeyRef>>;
    fn password(&self, item_id: &str) -> Answer<Option<Zeroizing<String>>>;
    fn code_seed(&self, item_id: &str) -> Answer<Option<Zeroizing<String>>>;
    fn passkey_key(&self, passkey: &PasskeyRef) -> Answer<Zeroizing<String>>;
    /// Whether a gateway holds a snapshot taken after the passkey was made.
    fn backed_up(&self, passkey: &PasskeyRef) -> bool;
    /// Keep a change. It is on disk when this returns.
    fn keep(&self, change: Change) -> Answer<()>;
}

pub(super) struct InVault(pub(super) Handle);

impl Source for InVault {
    fn slot(&self) -> &Slot {
        &self.0.fill
    }

    fn now_ms(&self) -> i64 {
        self.0.room_now_ms()
    }

    fn settings(&self) -> (Allowed, Option<CopyVersion>) {
        (allowed(&self.0), None)
    }

    fn fills_codes(&self) -> bool {
        !self.0.filling.watches()
    }

    fn open(&self, _: Option<(CopyVersion, FillKey)>) -> Answer<Arc<dyn Opened>> {
        let (key, key_id) = locker_key_of(&self.0)?;
        Ok(Arc::new(OpenVault {
            state: self.0.clone(),
            key,
            key_id,
        }))
    }

    fn refused(&self, at: &str) -> Answer<u32> {
        Ok(locker_key::count_failed_unlock(self.0.path(), at)?)
    }

    fn refusals(&self) -> Result<(u32, Option<String>)> {
        Ok(locker_key::read_failed_unlocks(self.0.path())?)
    }
}

pub(super) fn allowed(state: &HandleState) -> Allowed {
    state
        .device()
        .and_then(|store| Ok(store.get(ALLOWED_KEY)?))
        .map_or(Allowed::NOTHING, |kept| {
            let allowed = Allowed::of(kept.as_deref());
            Allowed {
                codes: allowed.codes && !state.filling.watches(),
                ..allowed
            }
        })
}

/// The key Locker is sealed under and its generation, made when Locker holds none yet.
///
/// # Errors
/// This vault's keys are not here, or it is not open.
pub(super) fn locker_key_of(state: &HandleState) -> Answer<(centraid_identity::LockerKey, String)> {
    let missing = || CoreError::Unavailable {
        reason: "this vault's keys are not on this phone".to_owned(),
    };
    let keys = state.keys.as_ref().ok_or_else(missing)?;
    let seed = keys.locker_seed.as_ref().ok_or_else(missing)?;
    let key = centraid_identity::derive::derive_locker_key(seed, keys.vault.index)
        .map_err(|_| missing())?;
    let mut vault = state.vault.lock().unwrap_or_else(PoisonError::into_inner);
    let vault = vault.as_mut().ok_or(CoreError::Unpaired)?;
    Ok((key, vault.locker_generation()?))
}

struct OpenVault {
    state: Handle,
    key: centraid_identity::LockerKey,
    key_id: String,
}

impl OpenVault {
    fn reading<T>(&self, read: impl FnOnce(&Connection) -> Answer<T>) -> Answer<T> {
        let mut answer = None;
        self.state.with_vault(|vault| {
            Ok(vault.read(|connection| {
                answer = Some(read(connection));
                Ok(())
            })?)
        })?;
        answer.unwrap_or(Err(Refusal::Ended))
    }

    fn plain(
        &self,
        row_id: &str,
        cell: &locker_key::SealedItemCell,
    ) -> Answer<Option<Zeroizing<String>>> {
        let (Some(value), Some(key_id)) = (&cell.ciphertext, &cell.key_id) else {
            return Ok(None);
        };
        if *key_id != self.key_id {
            return Err(Refusal::Damaged);
        }
        locker_key::decrypt_under_locker_key(self.key.as_bytes(), key_id, row_id, value)
            .map(|plain| Some(Zeroizing::new(plain)))
            .map_err(|_| Refusal::Damaged)
    }
}

impl Opened for OpenVault {
    fn logins(&self) -> Answer<Vec<LoginRef>> {
        self.reading(|connection| Ok(reads::logins(connection)?))
    }

    fn at(&self, address: &Address) -> Answer<BTreeSet<String>> {
        let found = self.reading(|connection| Ok(reads::items_at(connection, address)?))?;
        Ok(found.into_iter().collect())
    }

    fn version(&self, item_id: &str) -> Answer<i64> {
        self.reading(|connection| Ok(centraid_vault::history::edit_version(connection, item_id)?))
    }

    fn passkeys(&self, site: &str) -> Answer<Vec<PasskeyRef>> {
        self.reading(|connection| Ok(reads::passkeys_for_rp(connection, site)?))
    }

    fn password(&self, item_id: &str) -> Answer<Option<Zeroizing<String>>> {
        let cell = self.reading(|connection| {
            Ok(locker_key::sealed_item_cell(
                connection, item_id, "password",
            )?)
        })?;
        cell.map_or(Ok(None), |cell| {
            self.plain(&field_id_of(item_id, "password"), &cell)
        })
    }

    fn code_seed(&self, item_id: &str) -> Answer<Option<Zeroizing<String>>> {
        let held =
            self.reading(|connection| Ok(locker_key::sealed_code_cell(connection, item_id)?))?;
        held.map_or(Ok(None), |(field_id, cell)| self.plain(&field_id, &cell))
    }

    fn passkey_key(&self, passkey: &PasskeyRef) -> Answer<Zeroizing<String>> {
        let cell = self.reading(|connection| {
            Ok(locker_key::sealed_passkey_cell(
                connection,
                &passkey.item_id,
                &passkey.passkey_id,
            )?)
        })?;
        cell.map_or(Ok(None), |cell| self.plain(&passkey.passkey_id, &cell))?
            .ok_or(Refusal::Damaged)
    }

    fn backed_up(&self, passkey: &PasskeyRef) -> bool {
        let taken = self
            .state
            .call(&wire::Request {
                kind: Some(wire::request::Kind::BackupStatus(
                    wire::BackupStatusRequest::default(),
                )),
            })
            .ok()
            .and_then(|response| match response.kind {
                Some(wire::response::Kind::BackupStatus(status)) => status.last_snapshot_ms,
                _ => None,
            });
        taken.is_some_and(|taken| passkey.changed_ms < taken)
    }

    fn keep(&self, change: Change) -> Answer<()> {
        change::write(&self.state, &new_id(), &change)
    }
}
