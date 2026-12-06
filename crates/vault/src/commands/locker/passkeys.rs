//! An item's passkeys (#1214, I6): several to an item, each a row.
//!
//! STORAGE ONLY: this mints no challenge, signs nothing and speaks no WebAuthn. The site
//! (`rp_id`) is plain and searched, so passkey sign-in finds an item by the site it is for
//! (`locker_item_passkey_by_rp`); the `private_key` is `lk1:` ciphertext bound to the passkey's id,
//! kept in history as that ciphertext and never shown, indexed or turned into anything else.

use rusqlite::OptionalExtension;

use crate::commands::{CommandCondition, CommandCtx, CommandDefinition, Idempotency};
use crate::error::Result;

use super::custody::{
    ITEM_LIVE_CHECK, NONE, assert_fresh_id, assert_key_generation, assert_sealed_cell, sentence_of,
};
use super::fields::SEALED_VALUE_BUDGET_BYTES;
use super::schema::SEALED_PLACEHOLDER;
use super::{count, definition};

#[derive(serde::Deserialize)]
struct SetPasskeyInput {
    item_id: String,
    passkey_id: Option<String>,
    rp_id: String,
    rp_name: Option<String>,
    user_handle: Option<String>,
    user_name: Option<String>,
    display_name: Option<String>,
    credential_id: Option<String>,
    algorithm: Option<String>,
    sign_count: Option<i64>,
    private_key: Option<String>,
    key_id: Option<String>,
}

struct ExistingPasskey {
    rp_name: Option<String>,
    user_handle: Option<String>,
    user_name: Option<String>,
    display_name: Option<String>,
    credential_id: Option<String>,
    algorithm: Option<String>,
    sign_count: i64,
    private_key: Option<String>,
    key_id: Option<String>,
    created_at: i64,
}

fn sealing_value(input: &SetPasskeyInput) -> bool {
    input
        .private_key
        .as_deref()
        .is_some_and(|value| !value.is_empty() && value != SEALED_PLACEHOLDER)
}

fn refusal(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let input: SetPasskeyInput = ctx.parse_input()?;
    if input.rp_id.trim().is_empty() {
        return Ok(Some("a passkey is for a site".to_owned()));
    }
    if let Err(error) = assert_sealed_cell("private_key", input.private_key.as_deref()) {
        return Ok(Some(sentence_of(error)));
    }
    if input
        .private_key
        .as_deref()
        .is_some_and(|key| key.len() > SEALED_VALUE_BUDGET_BYTES)
    {
        return Ok(Some(format!(
            "that value is over the {SEALED_VALUE_BUDGET_BYTES}-byte budget for a sealed field"
        )));
    }
    if input.sign_count.is_some_and(|count| count < 0) {
        return Ok(Some("a passkey sign count cannot be negative".to_owned()));
    }
    if let Err(error) = assert_key_generation(input.key_id.as_deref(), sealing_value(&input), ctx) {
        return Ok(Some(sentence_of(error)));
    }
    let existing = match input.passkey_id.as_deref() {
        Some(id) => count(
            ctx,
            "SELECT COUNT(*) FROM locker_item_passkey WHERE id = ?1 AND item_id = ?2",
            &[id, &input.item_id],
        )?,
        None => 0,
    };
    if let Some(credential_id) = input.credential_id.as_deref() {
        let current_bytes = input
            .passkey_id
            .as_deref()
            .and_then(crate::id::try_parse_id_bytes);
        let conflict: i64 = match current_bytes {
            Some(ref passkey_bytes) => ctx.connection().query_row(
                "SELECT COUNT(*) FROM locker_item_passkey
                  WHERE rp_id = ?1 AND credential_id = ?2 AND id <> ?3",
                rusqlite::params![input.rp_id.trim(), credential_id, passkey_bytes.as_slice()],
                |row| row.get(0),
            )?,
            None => ctx.connection().query_row(
                "SELECT COUNT(*) FROM locker_item_passkey
                  WHERE rp_id = ?1 AND credential_id = ?2",
                rusqlite::params![input.rp_id.trim(), credential_id],
                |row| row.get(0),
            )?,
        };
        if conflict > 0 {
            return Ok(Some(
                "a passkey with that credential id already exists for this site".to_owned(),
            ));
        }
    }
    match input.passkey_id.as_deref() {
        None if sealing_value(&input) => Ok(Some(
            "a new passkey must carry the id its key was sealed against, because the \
             ciphertext's additional data binds it to that id"
                .to_owned(),
        )),
        Some(id) if existing == 0 => Ok(assert_fresh_id(ctx, "passkey_id", id)
            .err()
            .map(sentence_of)),
        _ => Ok(None),
    }
}

pub(super) fn set_passkey() -> CommandDefinition {
    static PRE: &[CommandCondition] = &[
        ITEM_LIVE_CHECK,
        CommandCondition {
            predicate: "passkey_is_for_a_site_and_its_key_is_sealed",
            check: refusal,
        },
    ];
    let mut definition = definition(
        "locker.set_passkey",
        r#"{
          "type": "object",
          "required": ["item_id", "rp_id"],
          "additionalProperties": false,
          "properties": {
            "item_id": { "type": "string", "minLength": 1 },
            "passkey_id": { "type": "string", "minLength": 1, "maxLength": 96 },
            "rp_id": { "type": "string", "minLength": 1 },
            "rp_name": { "type": "string" },
            "user_handle": { "type": "string" },
            "user_name": { "type": "string" },
            "display_name": { "type": "string" },
            "credential_id": { "type": "string" },
            "algorithm": { "type": "string" },
            "sign_count": { "type": "integer", "minimum": 0 },
            "private_key": { "type": "string" },
            "key_id": { "type": "string", "minLength": 1 }
          }
        }"#,
        Idempotency::Idempotent,
        PRE,
        NONE,
        |ctx| {
            let input: SetPasskeyInput = ctx.parse_input()?;
            let id = input.passkey_id.clone().unwrap_or_else(|| ctx.next_id());
            let id_bytes = crate::id::parse_id_bytes(&id)?;
            let item_id_bytes = crate::id::parse_id_bytes(&input.item_id)?;
            let existing: Option<ExistingPasskey> = ctx
                .connection()
                .query_row(
                    "SELECT rp_name, user_handle, user_name, display_name, credential_id, algorithm,
                            sign_count, private_key, key_id, created_at FROM locker_item_passkey
                      WHERE id = ?1 AND item_id = ?2",
                    [id_bytes.as_slice(), item_id_bytes.as_slice()],
                    |row| {
                        Ok(ExistingPasskey {
                            rp_name: row.get(0)?,
                            user_handle: row.get(1)?,
                            user_name: row.get(2)?,
                            display_name: row.get(3)?,
                            credential_id: row.get(4)?,
                            algorithm: row.get(5)?,
                            sign_count: row.get(6)?,
                            private_key: row.get(7)?,
                            key_id: row.get(8)?,
                            created_at: row.get(9)?,
                        })
                    },
                )
                .optional()?;
            // The placeholder, or no key, keeps the key and the generation it was sealed under
            // (a rename sends no `key_id`: a caller that never held the key has none to name).
            let (stored, stored_key_id) = match input.private_key.as_deref() {
                Some(SEALED_PLACEHOLDER) | None => existing
                    .as_ref()
                    .map_or((None, None), |row| (row.private_key.clone(), row.key_id.clone())),
                Some("") => (None, None),
                Some(key) => (Some(key.to_owned()), input.key_id.clone()),
            };
            let created_at = existing.as_ref().map_or(ctx.now_ms, |row| row.created_at);
            let rp_name = input
                .rp_name
                .or_else(|| existing.as_ref().and_then(|row| row.rp_name.clone()));
            let user_handle = input
                .user_handle
                .or_else(|| existing.as_ref().and_then(|row| row.user_handle.clone()));
            let user_name = input
                .user_name
                .or_else(|| existing.as_ref().and_then(|row| row.user_name.clone()));
            let display_name = input
                .display_name
                .or_else(|| existing.as_ref().and_then(|row| row.display_name.clone()));
            let credential_id = input
                .credential_id
                .or_else(|| existing.as_ref().and_then(|row| row.credential_id.clone()));
            let algorithm = input
                .algorithm
                .or_else(|| existing.as_ref().and_then(|row| row.algorithm.clone()));
            let sign_count = input
                .sign_count
                .unwrap_or_else(|| existing.as_ref().map_or(0, |row| row.sign_count));
            ctx.connection().execute(
                "INSERT INTO locker_item_passkey
                   (id, item_id, rp_id, rp_name, user_handle, user_name, display_name,
                    credential_id, algorithm, sign_count, private_key, key_id, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
                 ON CONFLICT(id) DO UPDATE SET
                   rp_id = excluded.rp_id,
                   rp_name = excluded.rp_name,
                   user_handle = excluded.user_handle,
                   user_name = excluded.user_name,
                   display_name = excluded.display_name,
                   credential_id = excluded.credential_id,
                   algorithm = excluded.algorithm,
                   sign_count = excluded.sign_count,
                   private_key = excluded.private_key,
                   key_id = excluded.key_id,
                   updated_at = excluded.updated_at",
                rusqlite::params![
                    id_bytes.as_slice(),
                    item_id_bytes.as_slice(),
                    input.rp_id.trim(),
                    rp_name,
                    user_handle,
                    user_name,
                    display_name,
                    credential_id,
                    algorithm,
                    sign_count,
                    stored,
                    stored_key_id,
                    created_at,
                    ctx.now_ms
                ],
            )?;
            ctx.touch(&input.item_id)?;
            Ok(serde_json::json!({ "item_id": input.item_id, "passkey_id": id }))
        },
    );
    definition.sealed_input = &["private_key"];
    definition
}

#[derive(serde::Deserialize)]
struct RemovePasskeyInput {
    item_id: String,
    passkey_id: String,
}

pub(super) fn remove_passkey() -> CommandDefinition {
    static PRE: &[CommandCondition] = &[
        ITEM_LIVE_CHECK,
        CommandCondition {
            predicate: "passkey_is_the_items_own",
            check: |ctx| {
                let found = count(
                    ctx,
                    "SELECT COUNT(*) FROM locker_item_passkey WHERE id = ?1 AND item_id = ?2",
                    &[
                        ctx.required_str("passkey_id")?,
                        ctx.required_str("item_id")?,
                    ],
                )?;
                Ok((found != 1).then(|| "that is not one of this item's passkeys".to_owned()))
            },
        },
    ];
    definition(
        "locker.remove_passkey",
        r#"{
          "type": "object",
          "required": ["item_id", "passkey_id"],
          "additionalProperties": false,
          "properties": {
            "item_id": { "type": "string", "minLength": 1 },
            "passkey_id": { "type": "string", "minLength": 1 }
          }
        }"#,
        Idempotency::Idempotent,
        PRE,
        NONE,
        |ctx| {
            let input: RemovePasskeyInput = ctx.parse_input()?;
            let passkey_id_bytes = crate::id::parse_id_bytes(&input.passkey_id)?;
            let item_id_bytes = crate::id::parse_id_bytes(&input.item_id)?;
            ctx.connection().execute(
                "DELETE FROM locker_item_passkey WHERE id = ?1 AND item_id = ?2",
                [passkey_id_bytes.as_slice(), item_id_bytes.as_slice()],
            )?;
            ctx.touch(&input.item_id)?;
            Ok(serde_json::json!({ "item_id": input.item_id, "passkey_id": input.passkey_id }))
        },
    )
}
