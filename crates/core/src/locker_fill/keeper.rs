//! THE APP'S SIDE OF THE COPY: when it is written, when it goes and what waits beside it is written.
//!
//! One keeper is shared by the phone's own core and every vault it opens. It holds the folder, the key while
//! the app runs, and which vault is in front: only that one is copied. A phone that names no folder keeps no
//! copy, and everything here does nothing.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use centraid_api_proto::core_v1 as wire;
use centraid_vault::commands::locker::reads;
use centraid_vault::custody::locker_key;
use centraid_vault::file::fill_copy::{FillFolder, FillKey, FillWatch};
use centraid_vault::rusqlite::Connection;
use wire::LockerFillCopied as Said;

use super::backup::{Backup, Judge};
use super::{Allowed, change, copy, source};
use crate::error::Result;
use crate::handle::HandleState;

#[derive(Clone, Default)]
pub struct Keeper {
    /// Outside the lock: it never changes, and what is asked while the lock is held may ask for it.
    folder: Option<FillFolder>,
    held: Arc<Mutex<Held>>,
}

#[derive(Default)]
struct Held {
    key: Option<FillKey>,
    front: Option<String>,
    /// What the vault in front may fill, once it was asked.
    allowed: Option<Allowed>,
    judge: Option<Judge>,
    /// How the backup of the vault in front stood when it was last asked.
    backup: Backup,
}

impl Keeper {
    #[must_use]
    pub fn at(folder: impl Into<PathBuf>, judge: Judge) -> Self {
        Self {
            folder: Some(FillFolder::at(folder)),
            held: Arc::new(Mutex::new(Held {
                judge: Some(judge),
                ..Held::default()
            })),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn watches(&self) -> bool {
        self.folder.is_some()
    }

    /// A failed or interrupted rewrite must not leave the extension with a permission that is gone.
    pub(crate) fn write_settings(
        &self,
        state: &HandleState,
        value: Option<&str>,
        save: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        let allowed = Allowed::of(value);
        state.fill.write_settings(allowed, || {
            let Some(folder) = &self.folder else {
                return save();
            };
            let mut held = self.lock();
            if held.front.is_some() && held.front != state.vault_hex() {
                return save();
            }
            let next = Allowed {
                codes: false,
                ..allowed
            };
            if folder.said().is_none_or(|said| said[0] & !next.said() != 0) {
                folder.remove_copy()?;
            }
            save()?;
            held.allowed = (next != Allowed::NOTHING).then_some(next);
            Ok(())
        })
    }

    /// Another vault is in front, or none: the copy of the one before goes first.
    pub fn bring_forward(&self, vault: Option<&str>) {
        let mut held = self.lock();
        if held.front.as_deref() == vault {
            return;
        }
        if held.front.is_some()
            && let Some(folder) = &self.folder
            && let Err(error) = folder.remove_copy()
        {
            tracing::error!(%error, "the copy of the vault before could not be removed");
        }
        held.front = vault.map(str::to_owned);
        held.allowed = None;
        held.backup = Backup::Off;
    }

    /// A vault is erased from this phone: what waited for it goes, and the key is never used again.
    pub fn erased(&self, vault: Option<&str>) {
        let mut held = self.lock();
        let Some(folder) = &self.folder else {
            return;
        };
        let gone = folder
            .remove_copy()
            .and_then(|()| vault.map_or(Ok(()), |vault| folder.forget(vault)))
            .and_then(|()| folder.spend(held.key.as_ref()));
        if let Err(error) = gone {
            tracing::error!(%error, "what filled from an erased vault could not be removed");
        }
        held.key = None;
        held.allowed = None;
        if held.front.as_deref() == vault {
            held.front = None;
        }
    }

    /// The copy no longer says what `vault` holds.
    ///
    /// # Errors
    /// It could not be removed, so the change must not go on.
    pub(crate) fn changing(&self, vault: Option<&str>) -> centraid_vault::Result<()> {
        let held = self.lock();
        match &self.folder {
            Some(folder) if held.front.is_none() || held.front.as_deref() == vault => {
                folder.remove_copy()
            }
            _ => Ok(()),
        }
    }

    /// What the phone says of the key and of filling, and what is to become of the key. `front` is the vault
    /// in front, when one is.
    ///
    /// # Errors
    /// The folder could not be read or cleared.
    pub(crate) fn say(
        &self,
        front: Option<&HandleState>,
        said: &wire::LockerFillCopy,
    ) -> Result<Said> {
        let Some(folder) = &self.folder else {
            return Ok(Said::Unspecified);
        };
        let key = FillKey::of(&said.key);
        let spent = key.as_ref().map_or(Ok(false), |key| folder.spent(key))?;
        let Some((state, vault)) = front.and_then(|state| Some((state, state.vault_hex()?))) else {
            return Ok(if spent { Said::Off } else { Said::Unspecified });
        };
        self.bring_forward(Some(&vault));
        let off = {
            let mut held = self.lock();
            let allowed = source::allowed(state);
            let off = said.off || allowed == Allowed::NOTHING;
            if key.is_none() || spent || off {
                folder.remove_copy()?;
            }
            held.key = key.filter(|_| !spent);
            held.allowed = (!off).then_some(allowed);
            off
        };
        if off {
            return self.stop(state, folder, &vault);
        }
        if self.lock().key.is_none() {
            return Ok(Said::NewKey);
        }
        self.settle(state)?;
        Ok(Said::Kept)
    }

    /// Write what waits, then make the copy true of `state`, the vault in front. Without a key there is
    /// nothing to do yet.
    ///
    /// # Errors
    /// The vault or the folder could not be read, or the copy could not be written.
    pub(crate) fn settle(&self, state: &HandleState) -> Result<()> {
        let Some(vault) = state.vault_hex() else {
            return Ok(());
        };
        let (folder, key) = {
            let mut held = self.lock();
            let (Some(folder), Some(key)) = (&self.folder, held.key.clone()) else {
                return Ok(());
            };
            if held.front.as_deref() != Some(vault.as_str()) {
                return Ok(());
            }
            held.allowed = Some(source::allowed(state)).filter(|now| *now != Allowed::NOTHING);
            (folder, key)
        };
        if self.lock().allowed.is_none() {
            return self.stop(state, folder, &vault).map(|_| ());
        }
        change::drain(state, folder, &key, &vault)?;
        self.ask_backup(state);
        let (refused, at) = locker_key::read_failed_unlocks(&folder.refusals())?;
        if refused > 0 {
            locker_key::move_failed_unlocks(&folder.refusals(), state.path(), at.as_deref())?;
        }
        let Some(watch) = state.fill_watch() else {
            return Ok(());
        };
        state.with_vault(|vault| Ok(vault.read(|connection| Ok(watch.write(connection)))?))?
    }

    /// The backup of `state` moved: the copy is written again when it says something else by now.
    pub(crate) fn backup_moved(&self, state: &HandleState) -> Result<()> {
        let mine = {
            let held = self.lock();
            held.key.is_some() && held.allowed.is_some() && held.front == state.vault_hex()
        };
        if !mine || !self.ask_backup(state) {
            return Ok(());
        }
        let Some(watch) = state.fill_watch() else {
            return Ok(());
        };
        state.with_vault(|vault| Ok(vault.read(|connection| Ok(watch.write(connection)))?))?
    }

    /// Whether the backup stands otherwise than was known. One that cannot be read works for nobody.
    fn ask_backup(&self, state: &HandleState) -> bool {
        let Some(judge) = self.lock().judge else {
            return false;
        };
        let now_ms = centraid_vault::Clock::now_ms(&centraid_vault::clock::SystemClock);
        let standing = state.backup_standing().map_or_else(
            |error| {
                tracing::warn!(%error, "how the backup stands could not be read for filling");
                Backup::Stopped
            },
            |status| judge(&status, now_ms),
        );
        let mut held = self.lock();
        let news = !held.backup.serves_for(standing);
        if news {
            held.backup = standing;
        }
        news
    }

    /// Filling is off: what waits is written while the key is still here, and then everything goes.
    fn stop(&self, state: &HandleState, folder: &FillFolder, vault: &str) -> Result<Said> {
        let key = self.lock().key.take();
        if let Some(key) = key
            && let Err(error) = change::drain(state, folder, &key, vault)
        {
            tracing::warn!(%error, "what was left for Locker could not be written");
        }
        let held = self.lock();
        folder.clear()?;
        drop(held);
        Ok(Said::Off)
    }

    pub(crate) fn watch(&self, vault: String, seed: centraid_identity::Seed, index: u32) -> Watch {
        Watch {
            keeper: self.clone(),
            vault,
            seed,
            index,
        }
    }
}

/// One vault's end of the keeper.
#[derive(Clone)]
pub(crate) struct Watch {
    keeper: Keeper,
    vault: String,
    seed: centraid_identity::Seed,
    index: u32,
}

impl Watch {
    fn write(&self, connection: &Connection) -> Result<()> {
        let held = self.keeper.lock();
        let (Some(folder), Some(key), Some(allowed)) =
            (&self.keeper.folder, &held.key, held.allowed)
        else {
            return Ok(());
        };
        if held.front.as_ref() != Some(&self.vault) {
            return Ok(());
        }
        let locker = centraid_identity::derive::derive_locker_key(&self.seed, self.index).map_err(
            |error| crate::error::CoreError::Unavailable {
                reason: error.to_string(),
            },
        )?;
        let fillable = reads::fillable(connection)?;
        let head = copy::Head {
            allowed,
            backup: held.backup,
        };
        copy::write(folder, key, &self.vault, head, &fillable, &locker).map(|_| ())
    }
}

impl FillWatch for Watch {
    fn watches(&self) -> bool {
        self.keeper.watches()
    }

    fn changing(&self) -> centraid_vault::Result<()> {
        self.keeper.changing(Some(&self.vault))
    }

    fn settled(&self, connection: &Connection) {
        if let Err(error) = self.write(connection) {
            tracing::warn!(%error, "what Locker fills could not be copied");
        }
    }
}
