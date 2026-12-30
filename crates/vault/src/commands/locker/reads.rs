//! What a screen, the autofill service and passkey sign-in ask Locker, as plain functions over a
//! connection (`Vault::read(|c| reads::…(c, …))`). None of them returns a sealed value: a sealed
//! field is a bit (`sealed`), and its ciphertext leaves only through the custody doors the core
//! opens behind the member's unlock.

use rusqlite::{Connection, OptionalExtension};

use crate::error::Result;

use super::addresses::{self, Address};
use super::schema::{expiry_display, is_month_key, is_sealed_kind};

/// Every address a live item keeps, by `locker_item_field_urls`: a saved address is compared by
/// rule, so no list of spellings can find it.
pub const ADDRESSES_SQL: &str = "SELECT f.item_id, f.value_text, f.match_mode
       FROM locker_item_field f JOIN entity e ON e.id = f.item_id
      WHERE f.kind = 'url' AND e.deleted_at IS NULL";

/// The live items that hold an address for this site or app, by id. Never a trashed item; an
/// archived one is still found.
///
/// # Errors
/// SQLite's refusal.
pub fn items_for_identifier(connection: &Connection, identifier: &str) -> Result<Vec<String>> {
    Address::parse(identifier).map_or_else(|| Ok(Vec::new()), |asked| items_at(connection, &asked))
}

/// [`items_for_identifier`] for an address already read.
///
/// # Errors
/// SQLite's refusal.
pub fn items_at(connection: &Connection, asked: &Address) -> Result<Vec<String>> {
    let mut statement = connection.prepare_cached(ADDRESSES_SQL)?;
    let mut rows = statement.query([])?;
    let mut found = Vec::new();
    while let Some(row) = rows.next()? {
        let saved: Option<String> = row.get(1)?;
        let mode: Option<String> = row.get(2)?;
        if saved.is_some_and(|saved| addresses::matches(&saved, mode.as_deref(), asked)) {
            found.push(crate::id::get_id(row, 0)?);
        }
    }
    found.sort();
    found.dedup();
    Ok(found)
}

/// One item that can fill a sign-in, by name. Never a secret: whether it holds one is a bit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginRef {
    pub item_id: String,
    pub title: String,
    pub username: Option<String>,
    /// The first address it is kept for.
    pub address: Option<String>,
    pub has_password: bool,
    pub has_code: bool,
}

/// Every live item with a name, a password or a one-time code to fill, one indexed walk of its own
/// fields to an item.
pub const LOGINS_SQL: &str = "SELECT i.id, e.title,
            (SELECT f.value_text FROM locker_item_field f
              WHERE f.item_id = i.id AND f.field_key = 'username' AND f.single = 1),
            (SELECT f.value_text FROM locker_item_field f
              WHERE f.item_id = i.id AND f.kind = 'url' ORDER BY f.position, f.id LIMIT 1),
            EXISTS (SELECT 1 FROM locker_item_field f
              WHERE f.item_id = i.id AND f.field_key = 'password' AND f.single = 1
                AND f.value_sealed IS NOT NULL),
            EXISTS (SELECT 1 FROM locker_item_field f
              WHERE f.item_id = i.id AND f.kind = 'otp' AND f.value_sealed IS NOT NULL)
       FROM locker_item i JOIN entity e ON e.id = i.id
      WHERE e.deleted_at IS NULL";

/// # Errors
/// SQLite's refusal.
pub fn logins(connection: &Connection) -> Result<Vec<LoginRef>> {
    let mut statement = connection.prepare_cached(LOGINS_SQL)?;
    let rows = statement.query_map([], |row| {
        Ok(LoginRef {
            item_id: crate::id::get_id(row, 0)?,
            title: row.get(1)?,
            username: row.get(2)?,
            address: row.get(3)?,
            has_password: row.get(4)?,
            has_code: row.get(5)?,
        })
    })?;
    let mut found = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    found.retain(|login| {
        login.has_password
            || login.has_code
            || login
                .username
                .as_deref()
                .is_some_and(|name| !name.is_empty())
    });
    Ok(found)
}

/// One passkey as sign-in finds it: which one, on which item. Never its key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PasskeyRef {
    pub passkey_id: String,
    pub item_id: String,
    pub rp_name: Option<String>,
    pub credential_id: Option<String>,
    pub user_handle: Option<String>,
    pub user_name: Option<String>,
    pub display_name: Option<String>,
    pub last_used_at: Option<String>,
    /// When it was made or its key replaced, in milliseconds.
    pub changed_ms: i64,
}

/// The passkeys held for a site (`rp_id`), across every live item, by `locker_item_passkey_by_rp`.
///
/// # Errors
/// SQLite's refusal.
pub fn passkeys_for_rp(connection: &Connection, rp_id: &str) -> Result<Vec<PasskeyRef>> {
    let Some(site) = addresses::passkey_site(rp_id) else {
        return Ok(Vec::new());
    };
    let mut statement = connection.prepare_cached(
        "SELECT p.id, p.item_id, p.rp_name, p.credential_id, p.user_handle, p.user_name,
                p.display_name, p.last_used_at, p.updated_at
           FROM locker_item_passkey p JOIN entity e ON e.id = p.item_id
          WHERE p.rp_id = ?1 AND e.deleted_at IS NULL",
    )?;
    let mut found: Vec<PasskeyRef> = statement
        .query_map([site], |row| {
            Ok(PasskeyRef {
                passkey_id: crate::id::get_id(row, 0)?,
                item_id: crate::id::get_id(row, 1)?,
                rp_name: row.get(2)?,
                credential_id: row.get(3)?,
                user_handle: row.get(4)?,
                user_name: row.get(5)?,
                display_name: row.get(6)?,
                last_used_at: row
                    .get::<_, Option<i64>>(7)?
                    .map(crate::clock::format_iso_ms),
                changed_ms: row.get(8)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    found.sort_by(|a, b| a.passkey_id.cmp(&b.passkey_id));
    Ok(found)
}

/// How many files an item holds.
///
/// # Errors
/// SQLite's refusal.
pub fn files_held(connection: &Connection, item_id: &str) -> Result<usize> {
    let Some(item) = crate::id::try_parse_id_bytes(item_id) else {
        return Ok(0);
    };
    let held: i64 = connection
        .prepare_cached(
            "SELECT count(*) FROM locker_item_field WHERE item_id = ?1 AND kind = 'file'",
        )?
        .query_row([item], |row| row.get(0))?;
    Ok(usize::try_from(held).unwrap_or(usize::MAX))
}

/// One field of an item, as a screen draws it.
#[derive(Debug, Clone, PartialEq)]
pub struct FieldView {
    pub field_id: String,
    pub field_key: Option<String>,
    pub section: String,
    pub label: String,
    pub kind: String,
    /// A plain field's value, as it is kept. `None` for a sealed field.
    pub value: Option<String>,
    /// How the screen shows a plain value: a card's expiry as `MM/YY`, else the value.
    pub display: Option<String>,
    /// Match rule for a `url` field (`domain`, `host`, `starts_with`, `exact`, `regex`, `never`).
    pub match_mode: Option<String>,
    /// Whether the field holds a secret (a bit: the value is not here).
    pub sealed: bool,
    /// When a secret's value last changed.
    pub value_set_at: Option<String>,
}

/// An item's fields in order, with no sealed value in them.
///
/// # Errors
/// SQLite's refusal.
pub fn fields_of(connection: &Connection, item_id: &str) -> Result<Vec<FieldView>> {
    let Some(item_id_bytes) = crate::id::try_parse_id_bytes(item_id) else {
        return Ok(Vec::new());
    };
    let item_type: Option<String> = connection
        .query_row(
            "SELECT type FROM locker_item WHERE id = ?1",
            [item_id_bytes.as_slice()],
            |row| row.get(0),
        )
        .optional()?;
    let item_type = item_type.unwrap_or_default();
    let mut statement = connection.prepare_cached(
        "SELECT id, field_key, section, label, kind, value_text, match_mode, value_set_at
           FROM locker_item_field WHERE item_id = ?1 ORDER BY position, id",
    )?;
    let rows = statement.query_map([item_id_bytes.as_slice()], |row| {
        let kind: String = row.get(4)?;
        let key: Option<String> = row.get(1)?;
        let value: Option<String> = row.get(5)?;
        let display = match (&key, &value) {
            (Some(key), Some(value)) if is_month_key(&item_type, key) => expiry_display(value),
            _ => value.clone(),
        };
        Ok(FieldView {
            field_id: crate::id::get_id(row, 0)?,
            field_key: key,
            section: row.get(2)?,
            label: row.get(3)?,
            sealed: is_sealed_kind(&kind),
            kind,
            value,
            display,
            match_mode: row.get(6)?,
            value_set_at: row
                .get::<_, Option<i64>>(7)?
                .map(crate::clock::format_iso_ms),
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}
