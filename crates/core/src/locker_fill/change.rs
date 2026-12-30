//! What filling writes: the same change is written at once by the app, or left beside the vault by a
//! process that holds no writer and written by the app later. Every secret in it is already sealed.

use centraid_vault::commands::locker::addresses::{self, Address};
use centraid_vault::commands::locker::reads::{LoginRef, PasskeyRef};
use centraid_vault::file::handoff;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::error::{CoreError, Result};
use crate::handle::HandleState;

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Sealed {
    pub value: String,
    pub key_id: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct NewItem {
    pub item_id: String,
    pub title: String,
    pub address: String,
    pub username: String,
    pub password: Option<Sealed>,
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
    pub key: Sealed,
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
        password: Sealed,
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

/// The changes left and not written yet, which are as true here as what the vault holds.
#[derive(Default)]
pub(super) struct Pending(Vec<Change>);

impl Pending {
    pub(super) fn of(state: &HandleState) -> Result<Self> {
        Ok(Self(
            waiting(state)?
                .into_iter()
                .filter_map(|(_, change)| change)
                .collect(),
        ))
    }

    pub(super) fn logins(&self, found: &mut Vec<LoginRef>) {
        for change in &self.0 {
            let item = match change {
                Change::Login { item } => item,
                Change::Passkey {
                    onto: None,
                    otherwise,
                    ..
                } => otherwise,
                _ => continue,
            };
            found.push(LoginRef {
                item_id: item.item_id.clone(),
                title: item.title.clone(),
                username: Some(item.username.clone()),
                address: Some(item.address.clone()),
                has_password: item.password.is_some(),
                has_code: false,
            });
        }
    }

    pub(super) fn matches(&self, asked: &Address) -> Vec<String> {
        let mut found = Vec::new();
        self.logins(&mut found);
        found
            .into_iter()
            .filter(|login| {
                login
                    .address
                    .as_deref()
                    .is_some_and(|saved| addresses::matches(saved, None, asked))
            })
            .map(|login| login.item_id)
            .collect()
    }

    pub(super) fn password(&self, item_id: &str) -> Option<Sealed> {
        self.0.iter().rev().find_map(|change| match change {
            Change::Login { item } if item.item_id == item_id => item.password.clone(),
            Change::Password {
                item_id: changed,
                password,
                ..
            } if changed == item_id => Some(password.clone()),
            _ => None,
        })
    }

    pub(super) fn passkeys(&self, site: &str, found: &mut Vec<PasskeyRef>) {
        for change in &self.0 {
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
    }

    pub(super) fn passkey_key(&self, passkey_id: &str) -> Option<Sealed> {
        self.0.iter().find_map(|change| match change {
            Change::Passkey { passkey, .. } if passkey.passkey_id == passkey_id => {
                Some(passkey.key.clone())
            }
            _ => None,
        })
    }
}

/// Keep a change: written now where this core holds the vault, left for the app where it does not.
/// It is on disk either way when this returns.
pub(super) fn keep(state: &HandleState, change: Change) -> Result<()> {
    let id = centraid_vault::Ids::next(&centraid_vault::clock::ClockIds::system());
    if state.fills_only() {
        let written = serde_json::to_vec(&Written { v: VERSION, change }).map_err(|_| {
            CoreError::Invariant {
                context: "a fill change is not JSON".to_owned(),
            }
        })?;
        return Ok(handoff::leave(state.path(), &id, &written)?);
    }
    write(state, &id, &change)
}

fn waiting(state: &HandleState) -> Result<Vec<(String, Option<Change>)>> {
    Ok(handoff::waiting(state.path())?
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

/// Write what another process of this phone left, oldest first. One that cannot be read or written
/// stays where it is and is tried again next time; the answer is how many stayed.
///
/// # Errors
/// The folder cannot be read, or a change that was written cannot be removed.
pub(crate) fn drain(state: &HandleState) -> Result<usize> {
    if state.fills_only() {
        return Ok(0);
    }
    let mut kept = 0;
    for (id, change) in waiting(state)? {
        let written = change.is_some_and(|change| match write(state, &id, &change) {
            Ok(()) => true,
            Err(error) => {
                tracing::warn!(%error, "a change left for Locker waits");
                false
            }
        });
        if written {
            handoff::written(state.path(), &id)?;
        } else {
            kept += 1;
        }
    }
    if kept > 0 {
        tracing::warn!(kept, "changes left for Locker could not be written yet");
    }
    Ok(kept)
}

fn write(state: &HandleState, id: &str, change: &Change) -> Result<()> {
    match change {
        Change::Login { item } => add(state, id, item),
        Change::Password {
            item_id,
            rev,
            password,
            otherwise,
        } => {
            let input = json!({
                "item_id": item_id,
                "expected_rev": rev,
                "fields": [{
                    "field_key": "password",
                    "value": password.value,
                    "key_id": password.key_id,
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
                        "private_key": passkey.key.value,
                        "key_id": passkey.key.key_id,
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

fn add(state: &HandleState, id: &str, item: &NewItem) -> Result<()> {
    let mut fields = vec![json!({ "field_key": "url", "value": item.address })];
    if !item.username.is_empty() {
        fields.push(json!({ "field_key": "username", "value": item.username }));
    }
    if let Some(password) = &item.password {
        fields.push(json!({
            "field_key": "password",
            "value": password.value,
            "key_id": password.key_id,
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
fn run(state: &HandleState, key: &str, name: &str, input: &serde_json::Value) -> Result<bool> {
    let asked = blake3::hash(key.as_bytes()).to_hex();
    let mark = centraid_vault::action_key::KeyMark { key, asked: &asked };
    state.command_keyed_then(name, input, key, false, Some(&mark), |vault, outcome| {
        Ok(outcome.status == centraid_vault::CommandStatus::Executed
            || vault.recall_key(key)?.is_some())
    })
}

fn not_kept() -> CoreError {
    CoreError::Refused {
        sentence: crate::words::locker_not_saved().to_owned(),
    }
}
