//! The rest between two sets, kept as the instant it ends so leaving the app never stretches it.

use serde::{Deserialize, Serialize};

const PREFIX: &str = "gym.rest.";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rest {
    v: u8,
    pub workout_id: String,
    pub exercise: String,
    pub ends_ms: i64,
    pub total_s: i64,
}

#[must_use]
pub fn key(vault_id: &str) -> String {
    format!("{PREFIX}{vault_id}")
}

impl Rest {
    #[must_use]
    pub fn starting(workout_id: &str, exercise: &str, now_ms: i64, seconds: i64) -> Self {
        Self {
            v: 1,
            workout_id: workout_id.to_owned(),
            exercise: exercise.to_owned(),
            ends_ms: now_ms + seconds * 1_000,
            total_s: seconds,
        }
    }

    #[must_use]
    pub fn read(stored: Option<&str>) -> Option<Self> {
        serde_json::from_str::<Self>(stored?)
            .ok()
            .filter(|rest| rest.v == 1)
    }

    #[must_use]
    pub fn stored(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}
