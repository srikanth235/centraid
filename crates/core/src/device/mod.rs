//! THE DEVICE STORE (app-plane §10, D1–D12): what the core keeps outside the vault, and the
//! registry that lists every key a shell or the core writes.

/// The setting the notification service reads: a versioned JSON object whose `value` is `"on"`
/// or `"off"`.
pub const DETAILS_KEY: &str = "settings.details";

pub const HIDDEN_CALENDARS_KEY: &str = "view.calendar.hidden";

#[derive(serde::Deserialize)]
pub struct CalendarVisibility {
    pub hidden: std::collections::BTreeSet<String>,
}

impl CalendarVisibility {
    pub(crate) fn read(store: &Checked<DirStore>) -> crate::error::Result<Self> {
        let Some(text) = store.get(HIDDEN_CALENDARS_KEY)? else {
            return Ok(Self {
                hidden: Default::default(),
            });
        };
        serde_json::from_str(&text).map_err(|_| crate::error::CoreError::Invariant {
            context: "invalid calendar visibility".to_owned(),
        })
    }
}

pub mod inbox;
pub mod member_widgets;
pub mod open_url;
pub mod registry;
pub mod store;
pub mod widget;

pub use registry::{DEVICE_KEYS, KeyDecl, KeyError, Owner, Place, Shape};
pub use store::{Checked, DeviceStore, DirStore, MemoryStore, StoreError};

use centraid_api_proto::core_v1 as wire;

impl From<StoreError> for crate::error::CoreError {
    fn from(error: StoreError) -> Self {
        match error {
            StoreError::Io(error) => Self::Unavailable {
                reason: error.to_string(),
            },
            refusal => Self::InvalidRequest {
                detail: refusal.to_string(),
            },
        }
    }
}

impl crate::handle::HandleState {
    /// A trusted Rust caller's write to a Core-owned Device key. Keeps the
    /// Shell's request authorization separate and applies registered side
    /// effects for settings and widget snapshot changes.
    pub(crate) fn device_core_write(
        &self,
        key: &str,
        value: Option<&str>,
    ) -> crate::error::Result<()> {
        let store = self.device()?;
        let save = || {
            match value {
                Some(value) => store.put_core_owned(key, value)?,
                None => store.delete_core_owned(key)?,
            }
            Ok(())
        };
        if key == crate::locker_fill::ALLOWED_KEY {
            self.filling.write_settings(self, value, save)?;
        } else {
            save()?;
        }
        self.device_write_effect(key);
        Ok(())
    }

    /// A shell's read or write of one device key, through the registry.
    pub(crate) fn device_call(
        &self,
        request: &wire::DeviceRequest,
    ) -> crate::error::Result<wire::DeviceResponse> {
        use wire::device_request::Kind as K;
        let store = self.device()?;
        let refused = |detail: String| crate::error::CoreError::InvalidRequest { detail };
        let declaration = |key: &str| {
            registry::find(key).ok_or_else(|| {
                refused("the device key is not available through this request".to_owned())
            })
        };
        let shell_readable = |key: &str| -> crate::error::Result<()> {
            let declaration = declaration(key)?;
            if declaration.place == Place::Keychain || declaration.owner == Owner::Backup {
                return Err(refused(
                    "the device key is not available through this request".to_owned(),
                ));
            }
            Ok(())
        };
        let shell_writable = |key: &str| -> crate::error::Result<()> {
            let declaration = declaration(key)?;
            if declaration.owner != Owner::Shell
                || !matches!(
                    declaration.place,
                    Place::Device | Place::Settings | Place::Files
                )
            {
                return Err(refused(
                    "the device key is not writable through this request".to_owned(),
                ));
            }
            Ok(())
        };
        match &request.kind {
            Some(K::Get(get)) => {
                shell_readable(&get.key)?;
                if self.vaults().is_some() && declaration(&get.key)?.owner == Owner::Core {
                    return Err(crate::error::CoreError::Unavailable {
                        reason: "no vault is open yet".to_owned(),
                    });
                }
                let value = store.get(&get.key)?;
                Ok(wire::DeviceResponse {
                    found: value.is_some(),
                    value: value.unwrap_or_default(),
                })
            }
            Some(K::Put(put)) => {
                shell_writable(&put.key)?;
                store.put(&put.key, &put.value)?;
                self.device_write_effect(&put.key);
                Ok(wire::DeviceResponse::default())
            }
            Some(K::Delete(delete)) => {
                shell_writable(&delete.key)?;
                store.delete(&delete.key)?;
                self.device_write_effect(&delete.key);
                Ok(wire::DeviceResponse::default())
            }
            None => Err(refused(
                "a device request names get, put or delete".to_owned(),
            )),
        }
    }

    fn device_write_effect(&self, key: &str) {
        match key {
            DETAILS_KEY => self.notify_push(),
            key if crate::notify::owns(key) => self.notify_push(),
            HIDDEN_CALENDARS_KEY => self.refresh_visible_widgets(),
            "settings.appearance" => self.events().invalidate("appearance"),
            "widget.member" => self.events().invalidate("widget.snapshots"),
            crate::locker_fill::ALLOWED_KEY if self.filling.watches() => {
                self.settle_filling();
                self.events().invalidate("locker.fill");
            }
            "widget.today" => self.events().invalidate("widget.today"),
            "widget.health" => self.events().invalidate("widget.health"),
            _ => {}
        }
    }
}

impl crate::handle::HandleState {
    /// A shell's drain of the share-in inbox.
    pub(crate) fn share_in_call(
        &self,
        request: &wire::ShareInRequest,
        cancellation: crate::handle::Cancellation,
    ) -> crate::error::Result<wire::ShareInResponse> {
        use inbox::{Fate, Route};
        if request.inbox_dir.is_empty() {
            return Err(crate::error::CoreError::InvalidRequest {
                detail: "the share-in drain names the inbox".to_owned(),
            });
        }
        let handle = if self.vaults().is_some() {
            self.foreground_if_shelved()
                .ok_or(crate::error::CoreError::Unpaired)?
        } else {
            crate::handle::Handle::of(self).ok_or(crate::error::CoreError::Closed)?
        };
        let owner = handle
            .vault_hex()
            .ok_or(crate::error::CoreError::Unpaired)?;
        let filer = inbox::CoreFiler {
            handle: &handle,
            owner: &owner,
            cancellation: cancellation.clone(),
        };
        let report = inbox::drain(std::path::Path::new(&request.inbox_dir), &filer, || {
            cancellation.check()
        })?;
        Ok(wire::ShareInResponse {
            notice: report.notice,
            items: report
                .items
                .into_iter()
                .map(|(uuid, fate)| {
                    let (fate, detail) = match fate {
                        Fate::Filed(route) => (
                            wire::ShareInFate::Filed,
                            match route {
                                Route::Note => "note",
                                Route::Photo => "photo",
                                Route::Document => "document",
                                Route::Vcard | Route::CsvPeople => "people",
                                Route::Ics => "event",
                                Route::Later(_) => "",
                            }
                            .to_owned(),
                        ),
                        Fate::Already => (wire::ShareInFate::Already, String::new()),
                        Fate::Kept(why) | Fate::Partial(why) => {
                            (wire::ShareInFate::Kept, why.to_owned())
                        }
                    };
                    wire::ShareInItem {
                        uuid,
                        fate: fate as i32,
                        detail,
                    }
                })
                .collect(),
        })
    }
}
