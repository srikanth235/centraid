//! Whether this phone says two days before the next period is likely, and the snooze it holds.

use serde::{Deserialize, Serialize};

const PREFIX: &str = "cycle.alert.";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Setting {
    pub on: bool,
    /// The likely day whose alert was snoozed, and the instant it was moved to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snoozed: Option<(String, i64)>,
}

#[derive(Serialize, Deserialize)]
struct Stored {
    v: u8,
    #[serde(flatten)]
    setting: Setting,
}

#[must_use]
pub fn key(vault_id: &str) -> String {
    format!("{PREFIX}{vault_id}")
}

impl Setting {
    /// What the phone kept; off when nothing readable is there.
    #[must_use]
    pub fn read(stored: Option<&str>) -> Self {
        stored
            .and_then(|raw| serde_json::from_str::<Stored>(raw).ok())
            .filter(|stored| stored.v == 1)
            .map(|stored| stored.setting)
            .unwrap_or_default()
    }

    #[must_use]
    pub fn stored(&self) -> String {
        serde_json::to_string(&Stored {
            v: 1,
            setting: self.clone(),
        })
        .unwrap_or_default()
    }
}
