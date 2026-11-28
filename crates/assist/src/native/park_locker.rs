//! A narrow Locker projection for confirmed parked writes.
//!
//! The model-facing world never receives a secret. This patch records only that a known sealed
//! field is present, using the same placeholder as `World::load_locker`; plain fields are copied
//! only when the current model world exposes them. Unknown field projections fail closed.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::native::door::Ran;
use crate::native::meta::Kind;
use crate::native::world::{Row, SEALED, Val, World};
use centraid_vault::commands::locker::schema::{
    ITEM_TYPES, SEALED_PLACEHOLDER, built_in, is_sealed_kind,
};

const MODELED_PLAIN: &[&str] = &["username", "url", "notes"];

fn ok(output: Value) -> Ran {
    Ran {
        ok: true,
        output,
        reason: None,
        predicate: None,
        inverse: None,
    }
}

fn refused(predicate: &str, reason: &str) -> Ran {
    Ran {
        ok: false,
        output: Value::Null,
        reason: Some(reason.to_owned()),
        predicate: Some(predicate.to_owned()),
        inverse: None,
    }
}

fn string<'a>(input: &'a Value, key: &str) -> Option<&'a str> {
    input.get(key).and_then(Value::as_str)
}

fn item_type(input: &Value, key: &str, fallback: Option<&str>) -> Result<&'static str, String> {
    let stated = string(input, key)
        .or(fallback)
        .ok_or_else(|| format!("error: {key} is required to project a Locker item"))?;
    ITEM_TYPES
        .iter()
        .copied()
        .find(|known| *known == stated)
        .ok_or_else(|| format!("error: park cannot project Locker item type {stated}"))
}

fn set_plain(row: &mut Row, key: &str, value: &str) -> Result<(), String> {
    if !MODELED_PLAIN.contains(&key) {
        return Ok(());
    }
    let static_key = match key {
        "username" => "username",
        "url" => "url",
        "notes" => "notes",
        _ => unreachable!(),
    };
    if value.is_empty() {
        row.fields.remove(static_key);
    } else {
        row.fields.insert(static_key, Val::Text(value.to_owned()));
    }
    Ok(())
}

fn set_field(row: &mut Row, item_type: &str, raw: &Value) -> Result<(), String> {
    let key = string(raw, "field_key")
        .ok_or_else(|| "error: park cannot project a Locker field without field_key".to_owned())?;
    let definition = built_in(item_type, key)
        .ok_or_else(|| format!("error: park cannot project unknown Locker field {key}"))?;
    let Some(value) = string(raw, "value") else {
        // A Locker form may omit a field to leave it untouched.
        return Ok(());
    };
    if is_sealed_kind(definition.kind) {
        if value == SEALED_PLACEHOLDER {
            return Ok(());
        }
        if value.is_empty() {
            row.extra.remove(definition.key);
            if definition.key == "content"
                && row.fields.get("notes") == Some(&Val::Text(SEALED.to_owned()))
            {
                row.fields.remove("notes");
            }
        } else {
            // A model-authored plaintext value is only an intent: the phone
            // seals it after the member's trusted Locker authorization. It has
            // no key id yet, so project presence without inventing one or
            // retaining the plaintext. An already-encrypted value carries a
            // key id; retain that proof and enforce consistency across fields.
            if let Some(key_id) = raw.get("key_id") {
                let key_id = key_id
                    .as_str()
                    .filter(|key_id| !key_id.is_empty())
                    .ok_or_else(|| {
                        "error: an encrypted Locker field needs a non-empty key_id".to_owned()
                    })?;
                if row
                    .extra
                    .get("key_id")
                    .is_some_and(|current| current != key_id)
                {
                    return Err("error: Locker fields use different key_id values".to_owned());
                }
                row.extra.insert("key_id", key_id.to_owned());
            }
            row.extra.insert(definition.key, SEALED.to_owned());
            if definition.key == "content" && item_type == "note" {
                row.fields.insert("notes", Val::Text(SEALED.to_owned()));
            }
        }
    } else {
        set_plain(row, definition.key, value)?;
    }
    Ok(())
}

fn type_value(item_type: &'static str) -> &'static str {
    Kind::LockerItem
        .spec()
        .field("type")
        .and_then(|field| field.model_value(item_type))
        .expect("every registered Locker type has a model value")
}

fn new_row(id: &str, title: &str, item_type: &'static str, now: &str) -> Row {
    Row {
        kind: Kind::LockerItem,
        id: id.to_owned(),
        name: title.trim().to_owned(),
        date: None,
        fields: BTreeMap::from([
            ("type", Val::Enum(type_value(item_type))),
            ("starred", Val::Bool(false)),
        ]),
        trashed: false,
        created: now.to_owned(),
        updated: now.to_owned(),
        extra: BTreeMap::new(),
    }
}

fn apply_fields(row: &mut Row, item_type: &'static str, input: &Value) -> Result<(), String> {
    let Some(fields) = input.get("fields") else {
        return Ok(());
    };
    let fields = fields
        .as_array()
        .ok_or_else(|| "error: park cannot project malformed Locker fields".to_owned())?;
    for field in fields {
        set_field(row, item_type, field)?;
    }
    if !row
        .extra
        .iter()
        .any(|(key, value)| *key != "key_id" && value == SEALED)
    {
        row.extra.remove("key_id");
    }
    Ok(())
}

/// Project only the model-visible consequences of `locker.add_item` and `locker.edit_item`.
pub(crate) fn apply(
    world: &mut World,
    now: &str,
    command: &str,
    input: &Value,
) -> Result<Ran, String> {
    match command {
        "locker.add_item" => {
            let id = string(input, "item_id")
                .filter(|id| !id.trim().is_empty())
                .ok_or_else(|| "error: locker.add_item needs item_id".to_owned())?;
            let title = string(input, "title")
                .filter(|title| !title.trim().is_empty())
                .ok_or_else(|| "error: a Locker item needs a title".to_owned())?;
            let item_type = item_type(input, "type", None)?;
            let key = (Kind::LockerItem, id.to_owned());
            if world.rows.contains_key(&key) {
                return Ok(refused("item_id_is_fresh", "that id is already in use"));
            }
            let mut row = new_row(id, title, item_type, now);
            apply_fields(&mut row, item_type, input)?;
            world.rows.insert(key, row);
            Ok(ok(json!({"item_id": id})))
        }
        "locker.edit_item" => {
            let id = string(input, "item_id")
                .filter(|id| !id.trim().is_empty())
                .ok_or_else(|| "error: locker.edit_item needs item_id".to_owned())?;
            let key = (Kind::LockerItem, id.to_owned());
            let Some(current) = world.rows.get(&key) else {
                return Ok(refused("item_is_live", "that Locker item is not available"));
            };
            if current.trashed {
                return Ok(refused("item_is_live", "that Locker item is not available"));
            }
            let old_type = current
                .field("type")
                .and_then(|value| match value {
                    Val::Enum(value) => Kind::LockerItem
                        .spec()
                        .field("type")
                        .and_then(|field| field.vault_value(value)),
                    _ => None,
                })
                .ok_or_else(|| "error: park cannot reverse the modeled Locker type".to_owned())?;
            let item_type = item_type(input, "type", Some(old_type))?;
            if input
                .get("remove")
                .and_then(Value::as_array)
                .is_some_and(|remove| !remove.is_empty())
            {
                return Err("error: park cannot project Locker field removal".to_owned());
            }
            let row = world.rows.get_mut(&key).expect("row checked above");
            if let Some(title) = string(input, "title") {
                let title = title.trim();
                if !title.is_empty() {
                    row.name = title.to_owned();
                }
            }
            row.fields.insert("type", Val::Enum(type_value(item_type)));
            apply_fields(row, item_type, input)?;
            row.updated = now.to_owned();
            Ok(ok(json!({"item_id": id})))
        }
        _ => Err(format!("error: park_locker does not handle {command}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn world_with_login() -> World {
        let mut world = World::default();
        world.rows.insert(
            (Kind::LockerItem, "item-1".to_owned()),
            new_row("item-1", "Mailbox", "login", "2026-11-28T00:00:00Z"),
        );
        world
    }

    #[test]
    fn edit_projects_sealed_presence_without_retaining_secret_value() {
        let secret = "PLANTED-PARK-SECRET";
        let mut world = world_with_login();
        let ran = apply(
            &mut world,
            "2026-11-28T01:00:00Z",
            "locker.edit_item",
            &json!({
                "item_id": "item-1",
                "fields": [{"field_key": "password", "value": secret, "key_id": "key-a"}]
            }),
        )
        .expect("the visible placeholder projection is supported");
        assert!(ran.ok);
        let row = world
            .rows
            .get(&(Kind::LockerItem, "item-1".to_owned()))
            .unwrap();
        assert_eq!(row.extra.get("password").map(String::as_str), Some(SEALED));
        assert_eq!(row.extra.get("key_id").map(String::as_str), Some("key-a"));
        assert!(!format!("{row:?}").contains(secret));
    }

    #[test]
    fn add_projects_plain_fields_and_sealed_presence_only() {
        let secret = "PLANTED-ADD-SECRET";
        let mut world = World::default();
        let ran = apply(
            &mut world,
            "2026-11-28T01:00:00Z",
            "locker.add_item",
            &json!({
                "item_id": "item-2",
                "type": "login",
                "title": "Mailbox",
                "fields": [
                    {"field_key": "username", "value": "ada"},
                    {"field_key": "password", "value": secret}
                ]
            }),
        )
        .expect("the visible fields are supported");
        assert!(ran.ok);
        let row = world
            .rows
            .get(&(Kind::LockerItem, "item-2".to_owned()))
            .unwrap();
        assert_eq!(row.field("username"), Some(&Val::Text("ada".to_owned())));
        assert_eq!(row.extra.get("password").map(String::as_str), Some(SEALED));
        assert!(
            !row.extra.contains_key("key_id"),
            "plaintext intent has no invented key id"
        );
        assert!(!format!("{row:?}").contains(secret));
    }

    #[test]
    fn plaintext_edit_preserves_an_existing_key_id_without_requiring_or_changing_it() {
        let secret = "PLANTED-EDIT-SECRET";
        let mut world = world_with_login();
        let row = world
            .rows
            .get_mut(&(Kind::LockerItem, "item-1".to_owned()))
            .unwrap();
        row.extra.insert("password", SEALED.to_owned());
        row.extra.insert("key_id", "existing-key".to_owned());

        let ran = apply(
            &mut world,
            "2026-11-28T01:00:00Z",
            "locker.edit_item",
            &json!({
                "item_id": "item-1",
                "fields": [{"field_key": "password", "value": secret}]
            }),
        )
        .expect("plaintext intent is safely projected as sealed presence");
        assert!(ran.ok);
        let row = world
            .rows
            .get(&(Kind::LockerItem, "item-1".to_owned()))
            .unwrap();
        assert_eq!(row.extra.get("password").map(String::as_str), Some(SEALED));
        assert_eq!(
            row.extra.get("key_id").map(String::as_str),
            Some("existing-key")
        );
        assert!(!format!("{row:?}").contains(secret));
    }

    #[test]
    fn unknown_field_projection_fails_closed_without_mutating_world() {
        let mut world = world_with_login();
        let before = world.clone();
        assert!(apply(
            &mut world,
            "2026-11-28T01:00:00Z",
            "locker.edit_item",
            &json!({
                "item_id": "item-1",
                "fields": [{"field_key": "custom-secret", "kind": "sealed", "value": "do-not-copy"}]
            }),
        )
        .is_err());
        assert_eq!(world.rows, before.rows);
    }

    #[test]
    fn inconsistent_sealed_key_ids_fail_closed_without_mutating_world() {
        let mut world = World::default();
        let before = world.clone();
        assert!(
            apply(
                &mut world,
                "2026-11-28T01:00:00Z",
                "locker.add_item",
                &json!({
                    "item_id": "item-2",
                    "type": "login",
                    "title": "Mailbox",
                    "fields": [
                        {"field_key": "password", "value": "secret-a", "key_id": "key-a"},
                    {"field_key": "otp_seed", "value": "secret-b", "key_id": "key-b"}
                    ]
                }),
            )
            .is_err()
        );
        assert_eq!(world.rows, before.rows);
    }

    #[test]
    fn every_supported_vault_type_round_trips_through_the_model_enum() {
        for vault_type in ITEM_TYPES {
            let model_type = type_value(vault_type);
            let reversed = Kind::LockerItem
                .spec()
                .field("type")
                .and_then(|field| field.vault_value(model_type));
            assert_eq!(reversed, Some(vault_type), "{vault_type}");
        }
    }
}
