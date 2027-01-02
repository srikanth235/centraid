//! Uniform 16-byte binary identifiers (`BLOB CHECK (length(...) = 16)`) for SQLite storage,
//! converted to and from standard UUID strings (and the 37 seeded `kind:slug` names) at the
//! wire, JSON, and FFI boundaries.

use std::sync::OnceLock;

use rusqlite::types::{Type, ValueRef};

use crate::error::{Result, VaultError};

/// The 37 seeded entity IDs written by `contracts/migrations/001_baseline.sql`.
pub const SEEDED_IDS: &[&str] = &[
    "category:income",
    "category:housing",
    "category:utilities",
    "category:food",
    "category:transport",
    "category:shopping",
    "category:health",
    "category:fun",
    "category:fees",
    "category:income.pay",
    "category:income.other",
    "category:housing.rent",
    "category:housing.home",
    "category:utilities.bills",
    "category:utilities.phone",
    "category:food.groceries",
    "category:food.dining",
    "category:transport.fuel",
    "category:transport.transit",
    "category:shopping.general",
    "category:health.care",
    "category:fun.subscriptions",
    "category:fun.entertainment",
    "category:fees.interest",
    "workout_kind:run",
    "workout_kind:walk",
    "workout_kind:cycle",
    "workout_kind:strength",
    "workout_kind:swim",
    "workout_kind:hike",
    "workout_kind:yoga",
    "workout_kind:other",
    "touch_kind:message",
    "touch_kind:call",
    "touch_kind:met-up",
    "relation:related",
    "calendar:default",
];

fn seeded_reverse_map() -> &'static [([u8; 16], &'static str)] {
    static MAP: OnceLock<Vec<([u8; 16], &'static str)>> = OnceLock::new();
    MAP.get_or_init(|| {
        SEEDED_IDS
            .iter()
            .map(|&slug| (derive_id_bytes(slug), slug))
            .collect()
    })
}

/// Deterministically derive a 16-byte UUIDv8-shaped identifier from a `kind:slug` or derived key.
#[must_use]
pub fn derive_id_bytes(slug: &str) -> [u8; 16] {
    let hash = blake3::hash(slug.as_bytes());
    let mut out = [0u8; 16];
    out.copy_from_slice(&hash.as_bytes()[..16]);
    out[6] = (out[6] & 0x0f) | 0x80;
    out[8] = (out[8] & 0x3f) | 0x80;
    out
}

fn parse_uuid_36(s: &str) -> Option<[u8; 16]> {
    let b = s.as_bytes();
    if b.len() != 36 || b[8] != b'-' || b[13] != b'-' || b[18] != b'-' || b[23] != b'-' {
        return None;
    }
    let hex_digit = |c: u8| -> Option<u8> {
        match c {
            b'0'..=b'9' => Some(c - b'0'),
            b'a'..=b'f' => Some(c - b'a' + 10),
            b'A'..=b'F' => Some(c - b'A' + 10),
            _ => None,
        }
    };
    let mut out = [0u8; 16];
    let mut byte_idx = 0usize;
    let mut i = 0usize;
    while i < 36 {
        if i == 8 || i == 13 || i == 18 || i == 23 {
            i += 1;
            continue;
        }
        let hi = hex_digit(b[i])?;
        let lo = hex_digit(b[i + 1])?;
        out[byte_idx] = (hi << 4) | lo;
        byte_idx += 1;
        i += 2;
    }
    Some(out)
}

#[must_use]
pub fn parse_uuid_bytes(s: &str) -> Option<[u8; 16]> {
    parse_uuid_36(s)
}

/// Parse a string identifier into its 16-byte binary storage form, or `None` when empty.
#[must_use]
pub fn try_parse_id_bytes(s: &str) -> Option<[u8; 16]> {
    if s.is_empty() {
        return None;
    }
    if let Some(uuid) = parse_uuid_36(s) {
        return Some(uuid);
    }
    Some(derive_id_bytes(s))
}

/// Parse a string identifier into its 16-byte binary storage form.
///
/// Standard 36-char hyphenated UUIDs are decoded directly; seeded `kind:slug` strings and
/// derived `<uuid>:<field>` keys are hashed deterministically via BLAKE3 into a UUIDv8-shaped
/// 16-byte value.
///
/// # Errors
/// [`VaultError::InvalidInput`] when `s` is empty.
pub fn parse_id_bytes(s: &str) -> Result<[u8; 16]> {
    try_parse_id_bytes(s).ok_or_else(|| VaultError::InvalidInput {
        name: "id".to_owned(),
        detail: "an identifier cannot be empty".to_owned(),
    })
}

/// Parse an optional string identifier into `Option<[u8; 16]>`.
///
/// # Errors
/// [`VaultError::InvalidInput`] when `Some("")` is given.
pub fn parse_opt_id_bytes(s: Option<&str>) -> Result<Option<[u8; 16]>> {
    s.map(parse_id_bytes).transpose()
}

/// Parse an `edge.label_key` string into `Vec<u8>`: empty string becomes 0-byte `x''`, non-empty
/// becomes 16-byte binary ID.
///
/// # Errors
/// [`VaultError::InvalidInput`] on invalid input.
pub fn parse_label_id_bytes(s: &str) -> Result<Vec<u8>> {
    if s.is_empty() {
        return Ok(Vec::new());
    }
    Ok(parse_id_bytes(s)?.to_vec())
}

/// Format a 16-byte binary identifier as its string representation.
///
/// Seeded concept/default IDs resolve back to their canonical `kind:slug` string; all other
/// 16-byte IDs format as standard lowercase hyphenated UUIDs.
///
/// # Errors
/// [`VaultError::Invariant`] when `bytes.len() != 16`.
pub fn format_id_bytes(bytes: &[u8]) -> Result<String> {
    let arr: [u8; 16] = bytes.try_into().map_err(|_| VaultError::Invariant {
        context: format!("expected a 16-byte binary id, got {} bytes", bytes.len()),
    })?;
    for &(ref seeded_bytes, slug) in seeded_reverse_map() {
        if *seeded_bytes == arr {
            return Ok(slug.to_owned());
        }
    }
    Ok(format_uuid_raw(&arr))
}

/// Format an `edge.label_key` binary cell: 0 bytes becomes `""`, 16 bytes formats via
/// [`format_id_bytes`].
///
/// # Errors
/// [`VaultError::Invariant`] when `bytes.len()` is neither 0 nor 16.
pub fn format_label_id_bytes(bytes: &[u8]) -> Result<String> {
    if bytes.is_empty() {
        return Ok(String::new());
    }
    format_id_bytes(bytes)
}

fn format_uuid_raw(b: &[u8; 16]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut buf = [0u8; 36];
    let mut pos = 0usize;
    for (i, &byte) in b.iter().enumerate() {
        if i == 4 || i == 6 || i == 8 || i == 10 {
            buf[pos] = b'-';
            pos += 1;
        }
        buf[pos] = HEX[(byte >> 4) as usize];
        buf[pos + 1] = HEX[(byte & 0x0f) as usize];
        pos += 2;
    }
    String::from_utf8(buf.to_vec()).expect("ASCII hex UUID")
}

fn decode_value_ref(idx: usize, value: ValueRef<'_>) -> rusqlite::Result<String> {
    match value {
        ValueRef::Blob(bytes) => format_id_bytes(bytes).map_err(|err| {
            rusqlite::Error::FromSqlConversionFailure(idx, Type::Blob, Box::new(err))
        }),
        ValueRef::Text(bytes) => std::str::from_utf8(bytes)
            .map(str::to_owned)
            .map_err(|err| {
                rusqlite::Error::FromSqlConversionFailure(idx, Type::Text, Box::new(err))
            }),
        other => Err(rusqlite::Error::InvalidColumnType(
            idx,
            String::new(),
            other.data_type(),
        )),
    }
}

fn decode_opt_value_ref(idx: usize, value: ValueRef<'_>) -> rusqlite::Result<Option<String>> {
    match value {
        ValueRef::Null => Ok(None),
        other => decode_value_ref(idx, other).map(Some),
    }
}

fn decode_label_value_ref(idx: usize, value: ValueRef<'_>) -> rusqlite::Result<String> {
    match value {
        ValueRef::Null => Ok(String::new()),
        ValueRef::Blob(bytes) => format_label_id_bytes(bytes).map_err(|err| {
            rusqlite::Error::FromSqlConversionFailure(idx, Type::Blob, Box::new(err))
        }),
        ValueRef::Text(bytes) => std::str::from_utf8(bytes)
            .map(str::to_owned)
            .map_err(|err| {
                rusqlite::Error::FromSqlConversionFailure(idx, Type::Text, Box::new(err))
            }),
        other => Err(rusqlite::Error::InvalidColumnType(
            idx,
            String::new(),
            other.data_type(),
        )),
    }
}

/// Read a 16-byte binary ID column from a `rusqlite::Row` by index.
///
/// # Errors
/// SQLite column or conversion error.
pub fn get_id(row: &rusqlite::Row<'_>, idx: usize) -> rusqlite::Result<String> {
    decode_value_ref(idx, row.get_ref(idx)?)
}

/// Read a 16-byte binary ID column from a `rusqlite::Row` by column name.
///
/// # Errors
/// SQLite column or conversion error.
pub fn get_id_by_name(row: &rusqlite::Row<'_>, name: &str) -> rusqlite::Result<String> {
    decode_value_ref(0, row.get_ref(name)?)
}

/// Read a nullable 16-byte binary ID column from a `rusqlite::Row` by index.
///
/// # Errors
/// SQLite column or conversion error.
pub fn get_opt_id(row: &rusqlite::Row<'_>, idx: usize) -> rusqlite::Result<Option<String>> {
    decode_opt_value_ref(idx, row.get_ref(idx)?)
}

/// Read a nullable 16-byte binary ID column from a `rusqlite::Row` by column name.
///
/// # Errors
/// SQLite column or conversion error.
pub fn get_opt_id_by_name(row: &rusqlite::Row<'_>, name: &str) -> rusqlite::Result<Option<String>> {
    decode_opt_value_ref(0, row.get_ref(name)?)
}

/// Read an `edge.label_id` binary column (NULL or 16-byte ID) from a `rusqlite::Row` by index.
///
/// # Errors
/// SQLite column or conversion error.
pub fn get_label_id(row: &rusqlite::Row<'_>, idx: usize) -> rusqlite::Result<String> {
    decode_label_value_ref(idx, row.get_ref(idx)?)
}

/// Whether `(table, column)` stores a 16-byte binary ID (`BLOB(16)`).
#[must_use]
pub fn is_id_column(table: &str, column: &str) -> bool {
    matches!(
        (table, column),
        ("vault", "self_id")
            | ("entity", "id" | "parent_id" | "trashed_by")
            | ("edge", "from_id" | "to_id")
            | ("mention", "source_id" | "token_id")
            | ("mention_match", "source_id" | "target_id" | "token_id")
            | (
                "person" | "place" | "note" | "document" | "account" | "thread" | "locker_item",
                "id"
            )
            | ("grouping" | "container", "id" | "cover_photo_id")
            | ("origin", "id" | "fills")
            | ("source", "id" | "origin_id" | "entity_id")
            | ("source_fingerprint", "source_id" | "origin_id")
            | ("revision", "entity_id" | "origin_id")
            | ("revision_blob", "entity_id")
            | ("search_owed", "after")
            | (
                "person_date" | "contact_point" | "reading",
                "id" | "person_id"
            )
            | ("event", "id" | "place_id")
            | ("event_attachment", "id" | "event_id")
            | ("event_guest", "id" | "event_id" | "person_id")
            | ("reminder", "id" | "entity_id" | "date_id" | "field_id")
            | ("occurrence", "series_id" | "place_id")
            | ("task", "id" | "series_id" | "section_id")
            | ("task_section", "id" | "list_id")
            | ("widget", "id")
            | ("task_filter", "id")
            | ("task_filter_pick", "filter_id" | "pick_id")
            | ("activity", "id" | "type_id" | "place_id")
            | ("measurement", "person_id" | "origin_id")
            | ("note_asset", "id" | "note_id")
            | ("photo", "id" | "edited_from" | "place_id")
            | ("goal", "id")
            | ("goal_entry", "entry_id" | "goal_id")
            | ("txn", "id" | "account_id")
            | ("transfer", "outflow_id" | "inflow_id")
            | ("txn_split", "txn_id" | "category_id")
            | ("txn_match_dismissal", "hand_id" | "statement_id")
            | (
                "money_repeat",
                "id" | "account_id" | "to_account_id" | "source_id"
            )
            | ("money_repeat_term", "repeat_id" | "category_id")
            | ("money_repeat_day", "repeat_id" | "txn_id" | "other_id")
            | ("budget", "category_id")
            | ("calendar_alert", "calendar_id")
            | ("birthday_alert_off" | "birthday_snooze", "person_id")
            | ("account", "loan_paying_id")
            | (
                "loan_payment",
                "loan_id" | "outflow_id" | "inflow_id" | "interest_id"
            )
            | ("checkpoint", "account_id")
            | ("rule", "id" | "category_id")
            | ("message", "thread_id")
            | ("message_part", "thread_id" | "entity_id")
            | (
                "locker_item_field" | "locker_item_passkey",
                "id" | "item_id"
            )
            | ("alert", "reminder_id")
    )
}

/// Whether `(table, column)` stores the nullable edge label or its primary key representation.
#[must_use]
pub fn is_label_id_column(table: &str, column: &str) -> bool {
    matches!((table, column), ("edge", "label_id" | "label_key"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uuid_round_trips_through_16_bytes() {
        let u = "01900000-0000-7000-8000-000000000042";
        let bytes = parse_id_bytes(u).expect("valid uuid");
        assert_eq!(bytes.len(), 16);
        assert_eq!(format_id_bytes(&bytes).expect("formats"), u);
        assert_eq!(parse_uuid_bytes(u), Some(bytes));
        assert_eq!(parse_uuid_bytes("Cubbon Park"), None);
        assert_eq!(parse_uuid_bytes("category:food"), None);
    }

    #[test]
    fn every_seeded_id_round_trips_and_is_distinct() {
        let mut seen = std::collections::BTreeSet::new();
        for &slug in SEEDED_IDS {
            let bytes = parse_id_bytes(slug).expect("seeded id");
            assert_eq!(bytes[6] >> 4, 8, "UUIDv8 version nibble for {slug}");
            assert_eq!(bytes[8] >> 6, 2, "RFC 9562 variant bits for {slug}");
            assert!(seen.insert(bytes), "collision on {slug}");
            assert_eq!(format_id_bytes(&bytes).expect("reverse lookup"), slug);
        }
        assert_eq!(seen.len(), SEEDED_IDS.len());
    }

    #[test]
    fn empty_id_is_rejected_and_label_id_allows_empty() {
        assert!(parse_id_bytes("").is_err());
        assert_eq!(
            parse_label_id_bytes("").expect("empty label"),
            Vec::<u8>::new()
        );
        assert_eq!(format_label_id_bytes(&[]).expect("empty label"), "");
        let rel = parse_label_id_bytes("relation:related").expect("seeded label");
        assert_eq!(rel.len(), 16);
        assert_eq!(
            format_label_id_bytes(&rel).expect("format seeded label"),
            "relation:related"
        );
    }
}
