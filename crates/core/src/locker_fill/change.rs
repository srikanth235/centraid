//! What filling writes: the same change is written at once by the app, or left sealed beside the copy by
//! the iPhone's fill extension and written by the app later.

use centraid_vault::commands::locker::field_id_of;
use centraid_vault::custody::locker_key;
use centraid_vault::file::fill_copy::{FillFolder, FillKey};
use serde::{Deserialize, Serialize};
use serde_json::json;
use zeroize::{Zeroize as _, Zeroizing};

use super::source::locker_key_of;
use super::{Answer, Refusal};
use crate::error::{CoreError, Result};
use crate::handle::HandleState;

/// A secret on its way into Locker. It prints as nothing and is wiped when dropped.
#[derive(Clone, Serialize, Deserialize)]
#[serde(transparent)]
pub(super) struct Secret(String);

impl Secret {
    pub(super) fn of(plain: &str) -> Self {
        Self(plain.to_owned())
    }

    pub(super) fn plain(&self) -> Zeroizing<String> {
        Zeroizing::new(self.0.clone())
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct NewItem {
    pub item_id: String,
    pub title: String,
    pub address: String,
    pub username: String,
    pub password: Option<Secret>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct NewPasskey {
    pub passkey_id: String,
    pub site: String,
    pub site_name: String,
    pub user_handle: String,
    pub user_name: String,
    pub display_name: String,
    pub credential_id: String,
    pub algorithm: String,
    pub key: Secret,
}

/// `otherwise` is the login kept when the item named is gone or was changed since, so nothing the
/// member agreed to keep is lost.
#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(super) enum Change {
    Login {
        item: NewItem,
    },
    Password {
        item_id: String,
        rev: i64,
        password: Secret,
        otherwise: NewItem,
    },
    Passkey {
        onto: Option<String>,
        otherwise: NewItem,
        passkey: NewPasskey,
    },
    Used {
        item_id: String,
        passkey_id: Option<String>,
        at: String,
    },
}

#[derive(Serialize, Deserialize)]
struct Written {
    v: u32,
    change: Change,
}

const VERSION: u32 = 1;
/// Past this many a use is not noted any more, so there is always room for what the member keeps.
const MOST_USES_BESIDE: usize = 100;

/// Leave a change for the app.
///
/// # Errors
/// It could not be sealed or written.
pub(super) fn leave(folder: &FillFolder, key: &FillKey, vault: &str, change: Change) -> Answer<()> {
    if matches!(change, Change::Used { .. }) && folder.count(vault)? >= MOST_USES_BESIDE {
        return Ok(());
    }
    let mut plain = Zeroizing::new(Vec::with_capacity(4096));
    serde_json::to_writer(&mut *plain, &Written { v: VERSION, change }).map_err(|_| {
        CoreError::Invariant {
            context: "a fill change is not JSON".to_owned(),
        }
    })?;
    Ok(folder.leave(key, vault, &super::new_id(), &plain)?)
}

/// The changes left for a vault, oldest first; `None` for one that cannot be read.
///
/// # Errors
/// The folder cannot be read.
pub(super) fn waiting(
    folder: &FillFolder,
    key: &FillKey,
    vault: &str,
) -> Result<Vec<(String, Option<Change>)>> {
    Ok(folder
        .waiting(key, vault)?
        .into_iter()
        .map(|left| {
            let change = left
                .bytes
                .and_then(|bytes| serde_json::from_slice::<Written>(&bytes).ok())
                .filter(|written| written.v == VERSION)
                .map(|written| written.change);
            (left.id, change)
        })
        .collect())
}

/// Write what the extension left, oldest first. One that cannot be read or written stays where it is and
/// is tried again next time; the answer is how many stayed.
///
/// # Errors
/// The folder cannot be read, or a change that was written cannot be removed.
pub(super) fn drain(
    state: &HandleState,
    folder: &FillFolder,
    key: &FillKey,
    vault: &str,
) -> Result<usize> {
    let mut kept = 0;
    for (id, change) in waiting(folder, key, vault)? {
        let written = change.is_some_and(|change| match write(state, &id, &change) {
            Ok(()) => true,
            Err(error) => {
                tracing::warn!(%error, "a change left for Locker waits");
                false
            }
        });
        if written {
            folder.written(vault, &id)?;
        } else {
            kept += 1;
        }
    }
    if kept > 0 {
        tracing::warn!(kept, "changes left for Locker could not be written yet");
    }
    Ok(kept)
}

struct Seal {
    key: centraid_identity::LockerKey,
    key_id: String,
}

impl Seal {
    fn of(state: &HandleState) -> Answer<Self> {
        let (key, key_id) = locker_key_of(state)?;
        Ok(Self { key, key_id })
    }

    fn close(&self, row_id: &str, secret: &Secret) -> Answer<String> {
        locker_key::encrypt_under_locker_key(self.key.as_bytes(), &self.key_id, row_id, &secret.0)
            .map_err(|_| Refusal::Damaged)
    }
}

pub(super) fn write(state: &HandleState, id: &str, change: &Change) -> Answer<()> {
    match change {
        Change::Login { item } => add(state, id, item),
        Change::Password {
            item_id,
            rev,
            password,
            otherwise,
        } => {
            let seal = Seal::of(state)?;
            let input = json!({
                "item_id": item_id,
                "expected_rev": rev,
                "fields": [{
                    "field_key": "password",
                    "value": seal.close(&field_id_of(item_id, "password"), password)?,
                    "key_id": seal.key_id,
                    "changed": true,
                }],
            });
            if run(state, &format!("fill:{id}"), "locker.edit_item", &input)? {
                Ok(())
            } else {
                add(state, id, otherwise)
            }
        }
        Change::Passkey {
            onto,
            otherwise,
            passkey,
        } => {
            let seal = Seal::of(state)?;
            let key = seal.close(&passkey.passkey_id, &passkey.key)?;
            let set = |item_id: &str| {
                run(
                    state,
                    &format!("fill:{id}"),
                    "locker.set_passkey",
                    &json!({
                        "item_id": item_id,
                        "passkey_id": passkey.passkey_id,
                        "rp_id": passkey.site,
                        "rp_name": passkey.site_name,
                        "user_handle": passkey.user_handle,
                        "user_name": passkey.user_name,
                        "display_name": passkey.display_name,
                        "credential_id": passkey.credential_id,
                        "algorithm": passkey.algorithm,
                        "private_key": key,
                        "key_id": seal.key_id,
                    }),
                )
            };
            if let Some(item_id) = onto
                && set(item_id)?
            {
                return Ok(());
            }
            add(state, &format!("{id}:item"), otherwise)?;
            if set(&otherwise.item_id)? {
                Ok(())
            } else {
                Err(not_kept())
            }
        }
        Change::Used {
            item_id,
            passkey_id,
            at,
        } => {
            let mut input = json!({ "item_id": item_id, "used_at": at });
            if let Some(passkey_id) = passkey_id {
                input["passkey_id"] = json!(passkey_id);
            }
            run(state, &format!("fill:{id}"), "locker.mark_used", &input).map(|_| ())
        }
    }
}

fn add(state: &HandleState, id: &str, item: &NewItem) -> Answer<()> {
    let mut fields = vec![json!({ "field_key": "url", "value": item.address })];
    if !item.username.is_empty() {
        fields.push(json!({ "field_key": "username", "value": item.username }));
    }
    if let Some(password) = &item.password {
        let seal = Seal::of(state)?;
        fields.push(json!({
            "field_key": "password",
            "value": seal.close(&field_id_of(&item.item_id, "password"), password)?,
            "key_id": seal.key_id,
        }));
    }
    let input = json!({
        "item_id": item.item_id,
        "type": "login",
        "title": item.title,
        "fields": fields,
    });
    if run(state, &format!("fill:{id}"), "locker.add_item", &input)? {
        Ok(())
    } else {
        Err(not_kept())
    }
}

/// Whether the command ran, now or on an earlier try: `key` is written in its own commit. `false` is
/// a refusal, such as an item that is no longer there.
fn run(state: &HandleState, key: &str, name: &str, input: &serde_json::Value) -> Answer<bool> {
    let asked = blake3::hash(key.as_bytes()).to_hex();
    let mark = centraid_vault::action_key::KeyMark { key, asked: &asked };
    Ok(
        state.command_keyed_then(name, input, key, false, Some(&mark), |vault, outcome| {
            Ok(outcome.status == centraid_vault::CommandStatus::Executed
                || vault.recall_key(key)?.is_some())
        })?,
    )
}

fn not_kept() -> Refusal {
    Refusal::Core(CoreError::Refused {
        sentence: crate::words::locker_not_saved().to_owned(),
    })
}
