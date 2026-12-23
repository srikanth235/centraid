//! Item commands: `locker.add_item`, `locker.import`, `locker.edit_item`,
//! `locker.duplicate_item`, `locker.counts` and `locker.export`.
//!
//! An item is an entity of its own kind like every other: its title, home, trash, star, archive,
//! tags, links, `[[title]]` and attachments are the vault's shared verbs (`entity.*`, `tag.*`,
//! `edge.add`, `link.add`), and this file adds only what an item's own rows are: its type, its
//! compromised flag and its fields.

use crate::commands::entity::{self, STALE_GUARD, with_rev};
use crate::commands::{
    CommandCondition, CommandCtx, CommandDefinition, Idempotency, Risk, arrival,
};
use crate::error::Result;
use crate::model::Kind;

use super::custody::{
    ITEM_LIVE_CHECK, NONE, assert_fresh_id, assert_key_generation, assert_sealed_cell, invalid,
    sentence_of,
};
use super::fields::{FieldIn, SEALED_VALUE_BUDGET_BYTES, field_schema, refusal_of, write_all};
use super::schema::{
    ITEM_TYPES, SEALED_PLACEHOLDER, built_in, field_id_of, is_sealed_kind, position_of,
};
use super::{definition, item_type_of};

fn fields_of(ctx: &CommandCtx<'_, '_>, key: &str) -> Result<Vec<FieldIn>> {
    match ctx.input.get(key) {
        None => Ok(Vec::new()),
        Some(value) => serde_json::from_value(value.clone())
            .map_err(|error| invalid(key, format!("a field list is malformed: {error}"))),
    }
}

fn item_id_refusal(ctx: &CommandCtx<'_, '_>, key: &str) -> Result<Option<String>> {
    fresh_id_refusal(ctx, key, ctx.required_str(key)?)
}

fn fresh_id_refusal(ctx: &CommandCtx<'_, '_>, key: &str, id: &str) -> Result<Option<String>> {
    if !crate::model::is_minted_id(id) {
        return Ok(Some("an item's id is a lowercase UUIDv7".to_owned()));
    }
    Ok(assert_fresh_id(ctx, key, id).err().map(sentence_of))
}

#[derive(serde::Deserialize)]
struct PasswordHistoryIn {
    value: String,
    key_id: String,
    last_used_at: Option<String>,
}

#[derive(serde::Deserialize)]
struct AddItemInput {
    item_id: String,
    #[serde(rename = "type")]
    item_type: String,
    title: String,
    compromised: Option<bool>,
    reprompt: Option<bool>,
    #[serde(default)]
    fields: Vec<FieldIn>,
    #[serde(default)]
    password_history: Vec<PasswordHistoryIn>,
    #[serde(default)]
    starred: bool,
}

fn password_history_refusal(
    ctx: &CommandCtx<'_, '_>,
    item_type: &str,
    history: &[PasswordHistoryIn],
) -> Result<Option<String>> {
    if history.is_empty() {
        return Ok(None);
    }
    if built_in(item_type, "password").is_none() {
        return Ok(Some(
            "only an item with a password field can carry password history".to_owned(),
        ));
    }
    for entry in history {
        if let Err(error) = assert_sealed_cell("password_history[].value", Some(&entry.value)) {
            return Ok(Some(sentence_of(error)));
        }
        if entry.value.is_empty() || entry.value == SEALED_PLACEHOLDER {
            return Ok(Some(
                "a password history entry needs a sealed password".to_owned(),
            ));
        }
        if entry.value.len() > SEALED_VALUE_BUDGET_BYTES {
            return Ok(Some(crate::error::TOO_LONG.to_owned()));
        }
        if let Err(error) = assert_key_generation(Some(&entry.key_id), true, ctx) {
            return Ok(Some(sentence_of(error)));
        }
        if let Some(ts) = entry.last_used_at.as_deref()
            && crate::clock::parse_iso_ms(ts).is_none_or(|ms| ms < 0)
        {
            return Ok(Some(
                "a password history entry's last_used_at must be an ISO-8601 UTC instant"
                    .to_owned(),
            ));
        }
    }
    Ok(None)
}

fn record_password_history(
    ctx: &CommandCtx<'_, '_>,
    item_id: &str,
    item_type: &str,
    history: &[PasswordHistoryIn],
) -> Result<()> {
    let Some(base_state) = crate::history::current_state(ctx.connection(), item_id)? else {
        return Err(crate::error::VaultError::Refused {
            sentence: "That item is no longer here.".to_owned(),
        });
    };
    let pwd_id = field_id_of(item_id, "password");
    let pwd_spec = built_in(item_type, "password").ok_or_else(|| {
        invalid(
            "password_history",
            "only an item with a password field can carry password history",
        )
    })?;
    let pwd_pos = position_of(item_type, "password");
    let item_id_bytes = crate::id::parse_id_bytes(item_id)?;
    let settling = ctx.settling_as();
    let origin_bytes = crate::id::parse_opt_id_bytes(settling.actor.origin_id())?;

    let mut insert_rev = ctx.connection().prepare_cached(
        "INSERT INTO revision (entity_id, seq, at, actor, origin_id, cause, shape, state, body, autosave)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, NULL, 0)",
    )?;
    let mut insert_blob = ctx.connection().prepare_cached(
        "INSERT INTO revision_blob (entity_id, seq, slot, blob, media_type)
         VALUES (?1, ?2, ?3, ?4, ?5)",
    )?;

    for (idx, entry) in history.iter().enumerate() {
        let seq = i64::try_from(idx + 1).unwrap_or(i64::MAX);
        let at_ms = entry
            .last_used_at
            .as_deref()
            .and_then(crate::clock::parse_iso_ms)
            .unwrap_or(ctx.now_ms);
        let mut state = base_state.clone();
        if let Some(serde_json::Value::Array(rows)) = state.get_mut("locker_item_field") {
            if let Some(existing) = rows.iter_mut().find_map(|row| {
                let obj = row.as_object_mut()?;
                (obj.get("id").and_then(serde_json::Value::as_str) == Some(pwd_id.as_str()))
                    .then_some(obj)
            }) {
                existing.insert(
                    "value_sealed".to_owned(),
                    serde_json::Value::String(entry.value.clone()),
                );
                existing.insert(
                    "key_id".to_owned(),
                    serde_json::Value::String(entry.key_id.clone()),
                );
                existing.insert(
                    "value_set_at".to_owned(),
                    serde_json::Value::Number(at_ms.into()),
                );
            } else {
                rows.push(serde_json::json!({
                    "id": pwd_id,
                    "field_key": "password",
                    "single": 1,
                    "claimed": 0,
                    "section": pwd_spec.section,
                    "label": pwd_spec.label,
                    "kind": pwd_spec.kind,
                    "value_text": null,
                    "match_mode": null,
                    "value_sealed": entry.value,
                    "value_blob": null,
                    "key_id": entry.key_id,
                    "value_set_at": at_ms,
                    "position": pwd_pos,
                    "created_at": at_ms,
                }));
                rows.sort_by(|a, b| {
                    let a_id = a
                        .get("id")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("");
                    let b_id = b
                        .get("id")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("");
                    a_id.cmp(b_id)
                });
            }
        }
        let mut lifted_blobs: Vec<(String, String)> = Vec::new();
        for slot in crate::history::BLOB_SLOTS {
            if slot.table == "locker_item_field"
                && let crate::history::SlotName::PerRow(prefix) = slot.slot
                && let Some(serde_json::Value::Array(rows)) = state.get_mut("locker_item_field")
            {
                for obj in rows.iter_mut().filter_map(serde_json::Value::as_object_mut) {
                    let Some(row_id) = obj
                        .get("id")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_owned)
                    else {
                        continue;
                    };
                    if let Some(serde_json::Value::String(hash)) = obj.get(slot.column) {
                        let hash = hash.clone();
                        obj.remove(slot.column);
                        lifted_blobs.push((format!("{prefix}:{row_id}"), hash));
                    }
                }
            }
        }
        insert_rev.execute(rusqlite::params![
            item_id_bytes.as_slice(),
            seq,
            at_ms,
            settling.actor.code(),
            origin_bytes.as_ref().map(<[u8; 16]>::as_slice),
            "locker.import_history",
            crate::history::SHAPE_VERSION,
            crate::canonical::canonical_json(&state)?,
        ])?;
        for (slot_name, hash) in &lifted_blobs {
            let hash_bytes = crate::blob::require_hash("blob", hash)?;
            insert_blob.execute(rusqlite::params![
                item_id_bytes.as_slice(),
                seq,
                slot_name,
                hash_bytes.as_slice(),
                None::<&str>,
            ])?;
        }
    }
    let version = i64::try_from(history.len()).unwrap_or(i64::MAX);
    ctx.connection().execute(
        "UPDATE entity SET edit_version = ?2 WHERE id = ?1",
        rusqlite::params![item_id_bytes.as_slice(), version],
    )?;
    Ok(())
}

fn new_item_refusal(ctx: &CommandCtx<'_, '_>, item: &AddItemInput) -> Result<Option<String>> {
    if let Some(sentence) = refusal_of(ctx, &item.item_id, &item.item_type, &item.fields)? {
        return Ok(Some(sentence));
    }
    password_history_refusal(ctx, &item.item_type, &item.password_history)
}

fn write_new_item(ctx: &CommandCtx<'_, '_>, item: &AddItemInput) -> Result<Vec<String>> {
    ctx.insert_entity_as(&item.item_id, Kind::LockerItem, item.title.trim())?;
    let id = crate::id::parse_id_bytes(&item.item_id)?;
    ctx.connection()
        .prepare_cached(
            "INSERT INTO locker_item (id, type, compromised, reprompt) VALUES (?1, ?2, ?3, ?4)",
        )?
        .execute(rusqlite::params![
            id.as_slice(),
            item.item_type,
            i64::from(item.compromised.unwrap_or(false)),
            i64::from(item.reprompt.unwrap_or(false))
        ])?;
    let written = write_all(ctx, &item.item_id, &item.item_type, &item.fields)?;
    arrival::record(ctx, &item.item_id, Kind::LockerItem)?;
    if item.starred {
        ctx.connection()
            .prepare_cached("UPDATE entity SET starred_at = ?2 WHERE id = ?1")?
            .execute(rusqlite::params![id.as_slice(), ctx.now_ms])?;
    }
    if !item.password_history.is_empty() {
        record_password_history(ctx, &item.item_id, &item.item_type, &item.password_history)?;
    }
    Ok(written)
}

macro_rules! new_item_properties {
    () => {
        concat!(
            r#""item_id": { "type": "string", "minLength": 1, "maxLength": 64 },
            "type": { "type": "string", "enum": "#,
            crate::lookups::vocab_json!(locker_type),
            r#" },
            "title": { "type": "string", "maxLength": 1000 },
            "compromised": { "type": "boolean" },
            "reprompt": { "type": "boolean" },
            "fields": { "type": "array", "maxItems": 200, "items": "#,
            field_schema!(),
            r#" },
            "password_history": {
              "type": "array",
              "maxItems": 200,
              "items": {
                "type": "object",
                "required": ["value", "key_id"],
                "additionalProperties": false,
                "properties": {
                  "value": { "type": "string", "minLength": 1 },
                  "key_id": { "type": "string", "minLength": 1 },
                  "last_used_at": { "type": ["string", "null"], "minLength": 1 }
                }
              }
            }"#
        )
    };
}

pub(super) fn add_item() -> CommandDefinition {
    static PRE: &[CommandCondition] = &[
        CommandCondition {
            predicate: "item_id_is_fresh",
            check: |ctx| item_id_refusal(ctx, "item_id"),
        },
        CommandCondition {
            predicate: "fields_and_history_are_well_formed_and_secrets_are_sealed",
            check: |ctx| new_item_refusal(ctx, &ctx.parse_input()?),
        },
    ];
    let mut definition = definition(
        "locker.add_item",
        concat!(
            r#"{
          "type": "object",
          "required": ["item_id", "type", "title"],
          "additionalProperties": false,
          "properties": {
            "#,
            new_item_properties!(),
            r#",
            "#,
            arrival::arrived_property!(),
            r#"
          }
        }"#
        ),
        Idempotency::Once,
        PRE,
        NONE,
        |ctx| {
            let input: AddItemInput = ctx.parse_input()?;
            let written = write_new_item(ctx, &input)?;
            Ok(serde_json::json!({
                "created_ids": [input.item_id.clone()],
                "item_id": input.item_id,
                "fields": written
            }))
        },
    );
    definition.sealed_input = &["fields[].value", "password_history[].value"];
    definition
}

#[derive(serde::Deserialize)]
struct ImportItemsInput {
    items: Vec<AddItemInput>,
}

pub(super) fn import() -> CommandDefinition {
    static PRE: &[CommandCondition] = &[CommandCondition {
        predicate: "every_item_id_is_fresh",
        check: |ctx| {
            let input: ImportItemsInput = ctx.parse_input()?;
            let mut seen = std::collections::BTreeSet::new();
            for item in &input.items {
                if !seen.insert(item.item_id.as_str()) {
                    return Ok(Some("two items cannot have one id".to_owned()));
                }
                if let Some(sentence) = fresh_id_refusal(ctx, "items", &item.item_id)? {
                    return Ok(Some(sentence));
                }
            }
            Ok(None)
        },
    }];
    let mut definition = definition(
        "locker.import",
        concat!(
            r#"{
          "type": "object",
          "description": "Adds a file's items in one commit. An item whose fields the vault refuses is left out and named in `left_out` by its place in the list.",
          "required": ["items"],
          "additionalProperties": false,
          "properties": {
            "items": {
              "type": "array",
              "minItems": 1,
              "maxItems": 10000,
              "items": {
                "type": "object",
                "required": ["item_id", "type", "title"],
                "additionalProperties": false,
                "properties": {
                  "#,
            new_item_properties!(),
            r#",
                  "starred": { "type": "boolean" }
                }
              }
            },
            "#,
            arrival::arrived_property!(),
            r#"
          }
        }"#
        ),
        Idempotency::Once,
        PRE,
        NONE,
        |ctx| {
            let input: ImportItemsInput = ctx.parse_input()?;
            let mut created = Vec::with_capacity(input.items.len());
            let mut left_out = Vec::new();
            for (at, item) in input.items.iter().enumerate() {
                if new_item_refusal(ctx, item)?.is_some() {
                    left_out.push(at);
                    continue;
                }
                write_new_item(ctx, item)?;
                created.push(item.item_id.as_str());
            }
            Ok(serde_json::json!({ "created_ids": created, "left_out": left_out }))
        },
    );
    definition.sealed_input = &["items"];
    definition
}

#[derive(serde::Deserialize)]
struct EditItemInput {
    item_id: String,
    #[serde(rename = "type")]
    item_type: Option<String>,
    title: Option<String>,
    compromised: Option<bool>,
    reprompt: Option<bool>,
    #[serde(default)]
    remove: Vec<String>,
}

/// Change an item's type. A field the new type does not define stays on the item, kept as an extra
/// field: still its own label and value, no longer a built-in the type's template knows.
fn retype(ctx: &CommandCtx<'_, '_>, item_id: &str, new_type: &str) -> Result<()> {
    let item_id_bytes = crate::id::parse_id_bytes(item_id)?;
    let keys: Vec<(String, String, String, bool)> = {
        let mut statement = ctx.connection().prepare(
            "SELECT id, field_key, kind, single FROM locker_item_field WHERE item_id = ?1 AND field_key IS NOT NULL",
        )?;
        let rows = statement.query_map([item_id_bytes.as_slice()], |row| {
            Ok((
                crate::id::get_id(row, 0)?,
                row.get(1)?,
                row.get(2)?,
                row.get::<_, i64>(3)? != 0,
            ))
        })?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    for (id, key, kind, single) in keys {
        let keeps_builtin =
            built_in(new_type, &key).is_some_and(|spec| spec.kind == kind && spec.single == single);
        if !keeps_builtin {
            let id_bytes = crate::id::parse_id_bytes(&id)?;
            ctx.connection().execute(
                "UPDATE locker_item_field SET field_key = NULL, single = 0, claimed = 0 WHERE id = ?1",
                [id_bytes.as_slice()],
            )?;
        }
    }
    ctx.connection().execute(
        "UPDATE locker_item SET type = ?2 WHERE id = ?1",
        rusqlite::params![item_id_bytes.as_slice(), new_type],
    )?;
    Ok(())
}

pub(super) fn edit_item() -> CommandDefinition {
    static PRE: &[CommandCondition] = &[
        STALE_GUARD[0],
        STALE_GUARD[1],
        ITEM_LIVE_CHECK,
        CommandCondition {
            predicate: "fields_are_well_formed_and_secrets_are_sealed",
            check: |ctx| {
                let item_id = ctx.required_str("item_id")?;
                let item_type = match ctx.optional_str("type") {
                    Some(stated) if ITEM_TYPES.contains(&stated) => stated.to_owned(),
                    Some(stated) => {
                        return Ok(Some(format!(
                            "`{stated}` is not a kind of item Locker keeps"
                        )));
                    }
                    None => item_type_of(ctx, item_id)?,
                };
                let fields = fields_of(ctx, "fields")?;
                if let Some(sentence) = refusal_of(ctx, item_id, &item_type, &fields)? {
                    return Ok(Some(sentence));
                }
                let input: EditItemInput = ctx.parse_input()?;
                for id in &input.remove {
                    let own = super::count(
                        ctx,
                        "SELECT COUNT(*) FROM locker_item_field WHERE id = ?1 AND item_id = ?2",
                        &[id, item_id],
                    )?;
                    if own != 1 {
                        return Ok(Some("that is not one of this item's fields".to_owned()));
                    }
                }
                Ok(None)
            },
        },
    ];
    let mut definition = definition(
        "locker.edit_item",
        concat!(
            r#"{
          "type": "object",
          "description": "Changes what it is given and nothing else: the title, the compromised flag, the fields it lists (each as locker.set_field would) and the field ids it removes. One save is one version.",
          "required": ["item_id"],
          "additionalProperties": false,
          "properties": {
            "item_id": { "type": "string", "minLength": 1 },
            "expected_rev": { "type": "integer", "minimum": 0 },
            "type": { "type": "string", "enum": "#,
            crate::lookups::vocab_json!(locker_type),
            r#",
              "description": "A new type for the item. A field the new type does not define stays on the item as an extra field." },
            "title": { "type": "string", "maxLength": 1000 },
            "compromised": { "type": "boolean" },
            "reprompt": { "type": "boolean" },
            "fields": { "type": "array", "maxItems": 200, "items": "#,
            field_schema!(),
            r#" },
            "remove": { "type": "array", "maxItems": 200, "items": { "type": "string", "minLength": 1 } }
          }
        }"#
        ),
        Idempotency::Idempotent,
        PRE,
        NONE,
        |ctx| {
            let input: EditItemInput = ctx.parse_input()?;
            let mut item_type = item_type_of(ctx, &input.item_id)?;
            if let Some(stated) = input.item_type.as_deref().filter(|t| *t != item_type) {
                retype(ctx, &input.item_id, stated)?;
                stated.clone_into(&mut item_type);
            }
            let fields = fields_of(ctx, "fields")?;
            if let Some(title) = input.title.as_deref() {
                entity::rename(ctx, &input.item_id, title.trim())?;
            }
            let item_id_bytes = crate::id::parse_id_bytes(&input.item_id)?;
            if let Some(compromised) = input.compromised {
                ctx.connection().execute(
                    "UPDATE locker_item SET compromised = ?2 WHERE id = ?1",
                    rusqlite::params![item_id_bytes.as_slice(), i64::from(compromised)],
                )?;
            }
            if let Some(reprompt) = input.reprompt {
                ctx.connection().execute(
                    "UPDATE locker_item SET reprompt = ?2 WHERE id = ?1",
                    rusqlite::params![item_id_bytes.as_slice(), i64::from(reprompt)],
                )?;
            }
            for id in &input.remove {
                let id_bytes = crate::id::parse_id_bytes(id)?;
                ctx.connection().execute(
                    "DELETE FROM locker_item_field WHERE id = ?1 AND item_id = ?2",
                    [id_bytes.as_slice(), item_id_bytes.as_slice()],
                )?;
            }
            let written = write_all(ctx, &input.item_id, &item_type, &fields)?;
            ctx.touch(&input.item_id)?;
            with_rev(
                ctx,
                &input.item_id,
                serde_json::json!({ "item_id": input.item_id, "fields": written }),
            )
        },
    );
    definition.sealed_input = &["fields[].value"];
    definition
}

#[derive(serde::Deserialize)]
struct DuplicateInput {
    item_id: String,
    new_item_id: String,
}

pub(super) fn duplicate_item() -> CommandDefinition {
    static PRE: &[CommandCondition] = &[
        ITEM_LIVE_CHECK,
        CommandCondition {
            predicate: "new_item_id_is_fresh",
            check: |ctx| item_id_refusal(ctx, "new_item_id"),
        },
        CommandCondition {
            predicate: "fields_are_well_formed_and_secrets_are_sealed",
            check: |ctx| {
                let item_type = item_type_of(ctx, ctx.required_str("item_id")?)?;
                let fields = fields_of(ctx, "fields")?;
                refusal_of(ctx, ctx.required_str("new_item_id")?, &item_type, &fields)
            },
        },
    ];
    let mut definition = definition(
        "locker.duplicate_item",
        concat!(
            r#"{
          "type": "object",
          "description": "A copy takes the source's plain fields, its tags and its type. Each secret (a sealed field, a one-time-code seed, a file) is sent by the core RE-SEALED against the copy's own field ids, in `fields`: a ciphertext is bound to its row and cannot be copied. The alias is not copied (one item holds it).",
          "required": ["item_id", "new_item_id"],
          "additionalProperties": false,
          "properties": {
            "item_id": { "type": "string", "minLength": 1 },
            "new_item_id": { "type": "string", "minLength": 1, "maxLength": 64 },
            "fields": { "type": "array", "maxItems": 200, "items": "#,
            field_schema!(),
            r#" }
          }
        }"#
        ),
        Idempotency::Once,
        PRE,
        NONE,
        |ctx| {
            let input: DuplicateInput = ctx.parse_input()?;
            let item_id_bytes = crate::id::parse_id_bytes(&input.item_id)?;
            let new_item_id_bytes = crate::id::parse_id_bytes(&input.new_item_id)?;
            let (source_title, source_type, compromised, reprompt): (String, String, i64, i64) =
                ctx.connection().query_row(
                    "SELECT e.title, i.type, i.compromised, i.reprompt FROM locker_item i
                       JOIN entity e ON e.id = i.id WHERE i.id = ?1",
                    [item_id_bytes.as_slice()],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
                )?;
            let title = format!("{source_title} copy");
            ctx.insert_entity_as(&input.new_item_id, Kind::LockerItem, &title)?;
            ctx.connection().execute(
                "INSERT INTO locker_item (id, type, compromised, reprompt) VALUES (?1, ?2, ?3, ?4)",
                rusqlite::params![
                    new_item_id_bytes.as_slice(),
                    source_type,
                    compromised,
                    reprompt
                ],
            )?;
            struct PlainFieldRow {
                key: Option<String>,
                section: String,
                label: String,
                kind: String,
                match_mode: Option<String>,
                position: f64,
                value: String,
            }
            // The plain fields come verbatim; the core's re-sealed secrets follow.
            let plain: Vec<PlainFieldRow> = {
                let mut statement = ctx.connection().prepare(
                    "SELECT field_key, section, label, kind, match_mode, position, value_text
                       FROM locker_item_field
                      WHERE item_id = ?1 AND claimed = 0 AND value_text IS NOT NULL
                      ORDER BY position, id",
                )?;
                let rows = statement.query_map([item_id_bytes.as_slice()], |row| {
                    Ok(PlainFieldRow {
                        key: row.get(0)?,
                        section: row.get(1)?,
                        label: row.get(2)?,
                        kind: row.get(3)?,
                        match_mode: row.get(4)?,
                        position: row.get(5)?,
                        value: row.get(6)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<_>>()?
            };
            let mut copied = Vec::new();
            for row in plain {
                let field = FieldIn {
                    field_key: row.key,
                    section: Some(row.section),
                    label: Some(row.label),
                    kind: Some(row.kind),
                    value: Some(row.value),
                    match_mode: row.match_mode.map(Some),
                    position: Some(row.position),
                    ..FieldIn::default()
                };
                copied.extend(write_all(ctx, &input.new_item_id, &source_type, &[field])?);
            }
            let resealed = fields_of(ctx, "fields")?;
            copied.extend(write_all(ctx, &input.new_item_id, &source_type, &resealed)?);
            // The source's tags come along; its star and archive do not. The copy is a new thing.
            ctx.connection().execute(
                "INSERT INTO edge (from_id, rel, to_id, created_at)
                 SELECT ?2, 'tagged', e.to_id, ?3 FROM edge e
                  WHERE e.from_id = ?1 AND e.rel = 'tagged'",
                rusqlite::params![
                    item_id_bytes.as_slice(),
                    new_item_id_bytes.as_slice(),
                    ctx.now_ms
                ],
            )?;
            Ok(serde_json::json!({
                "item_id": input.new_item_id.clone(),
                "created_ids": [input.new_item_id.clone()],
                "title": title,
                "fields": copied,
            }))
        },
    );
    definition.sealed_input = &["fields[].value"];
    definition
}

pub(super) fn counts() -> CommandDefinition {
    definition(
        "locker.counts",
        r#"{ "type": "object", "additionalProperties": false, "properties": {} }"#,
        Idempotency::RetrySafe,
        NONE,
        NONE,
        |ctx| {
            let one = |sql: &str| -> Result<i64> {
                Ok(ctx.connection().query_row(sql, [], |row| row.get(0))?)
            };
            // Trash wins over archive, as for every kind.
            let mut statement = ctx.connection().prepare(
                "SELECT i.type, COUNT(*) FROM locker_item i JOIN entity e ON e.id = i.id
                  WHERE e.deleted_at IS NULL AND e.archived_at IS NULL
                  GROUP BY i.type ORDER BY i.type",
            )?;
            let by_type: Vec<serde_json::Value> = statement
                .query_map([], |row| {
                    Ok(serde_json::json!({
                        "type": row.get::<_, String>(0)?,
                        "n": row.get::<_, i64>(1)?
                    }))
                })?
                .collect::<rusqlite::Result<_>>()?;
            Ok(serde_json::json!({
                "live": one("SELECT COUNT(*) FROM locker_item i JOIN entity e ON e.id = i.id
                              WHERE e.deleted_at IS NULL AND e.archived_at IS NULL")?,
                "archived": one("SELECT COUNT(*) FROM locker_item i JOIN entity e ON e.id = i.id
                              WHERE e.deleted_at IS NULL AND e.archived_at IS NOT NULL")?,
                "trashed": one("SELECT COUNT(*) FROM locker_item i JOIN entity e ON e.id = i.id
                              WHERE e.deleted_at IS NOT NULL")?,
                "by_type": by_type,
            }))
        },
    )
}

/// LOCKER'S OWN EXPORT, the only way an item's contents leave the phone (nothing else reads a
/// Locker table: "Export everything" leaves Locker out and an item has no share).
///
/// It is a mass reveal of secrets, so it is confirmed, high-risk, and REFUSED on a phone with no
/// passcode (`device_passcode`, which the shell states from the platform: a phone with nothing
/// protecting it would hand the export to whoever holds it). The command answers the plain values
/// and each secret as the ciphertext it is, with its key generation and the field id it is bound
/// to; the core, which holds `K`, opens them into the file. The file's own bytes (a sealed file)
/// are named by hash and read from the store sealed, then opened by the core the same way.
/// An export stamps no item: a file is not a use of any one of them.
pub(super) fn export() -> CommandDefinition {
    static PRE: &[CommandCondition] = &[CommandCondition {
        predicate: "phone_has_a_passcode",
        check: |ctx| {
            let secured = ctx
                .input
                .get("device_passcode")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            Ok((!secured).then(|| {
                "Locker's export needs a passcode on this phone: set one in Settings, then \
                 try again"
                    .to_owned()
            }))
        },
    }];
    let mut definition = definition(
        "locker.export",
        r#"{
          "type": "object",
          "required": ["confirm", "device_passcode"],
          "additionalProperties": false,
          "properties": {
            "confirm": { "type": "boolean", "const": true },
            "device_passcode": { "type": "boolean" },
            "include_trashed": { "type": "boolean" },
            "passphrase": { "type": "string", "minLength": 1 }
          }
        }"#,
        Idempotency::RetrySafe,
        PRE,
        NONE,
        |ctx| {
            let include_trashed = ctx
                .input
                .get("include_trashed")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            let predicate = if include_trashed {
                ""
            } else {
                "WHERE e.deleted_at IS NULL"
            };
            let mut items_statement = ctx.connection().prepare(&format!(
                "SELECT i.id, i.type, e.title, i.compromised, i.reprompt, e.created_at, e.updated_at,
                        e.archived_at, e.deleted_at, i.last_used_at
                   FROM locker_item i JOIN entity e ON e.id = i.id
                 {predicate} ORDER BY e.created_at, i.id"
            ))?;
            let mut fields = ctx.connection().prepare(
                "SELECT id, field_key, section, label, kind, value_text, match_mode, value_sealed,
                        value_blob, key_id, value_set_at
                   FROM locker_item_field WHERE item_id = ?1 ORDER BY position, id",
            )?;
            let mut passkeys = ctx.connection().prepare(
                "SELECT id, rp_id, rp_name, user_handle, user_name, display_name, credential_id,
                        algorithm, sign_count, private_key, key_id
                   FROM locker_item_passkey WHERE item_id = ?1 ORDER BY id",
            )?;
            struct ExportItemRow {
                item_id: String,
                item_type: String,
                title: String,
                compromised: String,
                reprompt: bool,
                created_at: Option<String>,
                updated_at: Option<String>,
                archived_at: Option<String>,
                deleted_at: Option<String>,
                last_used_at: Option<String>,
            }
            let rows: Vec<ExportItemRow> = items_statement
                .query_map([], |row| {
                    let instant = |col: usize| -> rusqlite::Result<Option<String>> {
                        Ok(row
                            .get::<_, Option<i64>>(col)?
                            .map(crate::clock::format_iso_ms))
                    };
                    Ok(ExportItemRow {
                        item_id: crate::id::get_id(row, 0)?,
                        item_type: row.get(1)?,
                        title: row.get(2)?,
                        compromised: row.get::<_, i64>(3)?.to_string(),
                        reprompt: row.get::<_, i64>(4)? != 0,
                        created_at: instant(5)?,
                        updated_at: instant(6)?,
                        archived_at: instant(7)?,
                        deleted_at: instant(8)?,
                        last_used_at: instant(9)?,
                    })
                })?
                .collect::<rusqlite::Result<_>>()?;
            let mut items = Vec::with_capacity(rows.len());
            for row_item in rows {
                let item_id = row_item.item_id;
                let item_id_bytes = crate::id::parse_id_bytes(&item_id)?;
                let field_rows: Vec<serde_json::Value> = fields
                    .query_map([item_id_bytes.as_slice()], |row| {
                        let kind: String = row.get(4)?;
                        let value_set_at = row
                            .get::<_, Option<i64>>(10)?
                            .map(crate::clock::format_iso_ms);
                        let mut field = serde_json::json!({
                            "field_id": crate::id::get_id(row, 0)?,
                            "field_key": row.get::<_, Option<String>>(1)?,
                            "section": row.get::<_, String>(2)?,
                            "label": row.get::<_, String>(3)?,
                            "kind": kind,
                            "match_mode": row.get::<_, Option<String>>(6)?,
                            "value_set_at": value_set_at,
                        });
                        if is_sealed_kind(&kind) {
                            field["sealed"] = row.get::<_, Option<String>>(7)?.into();
                            field["key_id"] = row.get::<_, Option<String>>(9)?.into();
                            let blob = row
                                .get::<_, Option<Vec<u8>>>(8)?
                                .map(|b| crate::blob::encode_hash(&b));
                            field["blob"] = blob.into();
                        } else {
                            field["value"] = row.get::<_, Option<String>>(5)?.into();
                        }
                        Ok(field)
                    })?
                    .collect::<rusqlite::Result<_>>()?;
                let passkey_rows: Vec<serde_json::Value> = passkeys
                    .query_map([item_id_bytes.as_slice()], |row| {
                        Ok(serde_json::json!({
                            "passkey_id": crate::id::get_id(row, 0)?,
                            "rp_id": row.get::<_, String>(1)?,
                            "rp_name": row.get::<_, Option<String>>(2)?,
                            "user_handle": row.get::<_, Option<String>>(3)?,
                            "user_name": row.get::<_, Option<String>>(4)?,
                            "display_name": row.get::<_, Option<String>>(5)?,
                            "credential_id": row.get::<_, Option<String>>(6)?,
                            "algorithm": row.get::<_, Option<String>>(7)?,
                            "sign_count": row.get::<_, i64>(8)?,
                            "private_key": row.get::<_, Option<String>>(9)?,
                            "key_id": row.get::<_, Option<String>>(10)?,
                        }))
                    })?
                    .collect::<rusqlite::Result<_>>()?;
                items.push(serde_json::json!({
                    "item_id": item_id,
                    "type": row_item.item_type,
                    "title": row_item.title,
                    "compromised": row_item.compromised,
                    "reprompt": row_item.reprompt,
                    "created_at": row_item.created_at,
                    "updated_at": row_item.updated_at,
                    "archived_at": row_item.archived_at,
                    "deleted_at": row_item.deleted_at,
                    "last_used_at": row_item.last_used_at,
                    "fields": field_rows,
                    "passkeys": passkey_rows,
                }));
            }
            Ok(serde_json::json!({
                "exported_at": ctx.now,
                "item_count": items.len(),
                "items": items,
            }))
        },
    );
    definition.risk = Risk::High;
    definition.confirm = true;
    definition
}
