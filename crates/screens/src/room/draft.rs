//! An unsaved new item, kept on this phone only (ruling 29): written as it is typed, read when its
//! form opens again, and gone once it is saved or thrown away. Another vault never sees it.

use serde_json::{Map, Value, json};

use super::door::Door;

fn key(door: &dyn Door, kind: &str) -> Option<String> {
    let vault = door.vault_id();
    (!vault.is_empty()).then(|| format!("draft.{vault}.{kind}"))
}

/// What was kept for a new `kind`.
pub(super) fn read(door: &dyn Door, kind: &str) -> Option<Map<String, Value>> {
    let held: Value = serde_json::from_str(&door.device_get(&key(door, kind)?)?).ok()?;
    if held["v"] != 1 || held["kind"] != kind {
        return None;
    }
    held["fields"].as_object().cloned()
}

/// Keep `fields` for a new `kind`; false when this phone could not.
pub(super) fn write(door: &dyn Door, kind: &str, fields: &Value) -> bool {
    key(door, kind).is_some_and(|key| {
        let held = json!({ "v": 1, "kind": kind, "fields": fields, "saved_at": door.now_ms() });
        door.device_put(&key, &held.to_string()).is_ok()
    })
}

pub(super) fn clear(door: &dyn Door, kind: &str) {
    if let Some(key) = key(door, kind) {
        let _ = door.device_delete(&key);
    }
}
