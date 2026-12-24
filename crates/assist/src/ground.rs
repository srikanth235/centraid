use serde::{Deserialize, Serialize};

use crate::state::EntityHandle;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ValueKind {
    Date,
    Money,
    Number,
    Phone,
    Email,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AmbiguousGroup {
    pub handle: String,
    pub surface: String,
    pub candidates: Vec<EntityHandle>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CeixHit {
    pub kind: String,
    pub entity_id: String,
    pub title: String,
    pub exact: bool,
    /// The line of its text that matched, when its title did not.
    pub line: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultMatch {
    pub handle: String,
    pub kind: String,
    pub entity_id: String,
    pub title: String,
    pub detail: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub overlap_words: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScreenFocus {
    pub app: Option<String>,
    pub entity: Option<EntityHandle>,
    pub visible_cards: Vec<EntityHandle>,
    pub event_start_iso: Option<String>,
}
