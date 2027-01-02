//! The follow merge engine: origin upsert, matching, scalar/child merge,
//! tombstones, absence settling, and `apply`.

use std::collections::BTreeSet;

use rusqlite::{Connection, OptionalExtension};
use serde_json::{Map, Value as Json};

use crate::blob;
use crate::commands::entity::{self, trash_stamp};
use crate::commands::{CommandCtx, origin_cursor};
use crate::error::{Result, VaultError};
use crate::history::Actor;

use super::commands::{SystemRow, system_row};
use super::systems::stated_title;
use super::{DOUBTED_AT_LEAST, Gone, Home, Match, OriginRow, SystemMap};

// ---------------------------------------------------------------------------
// Values
// ---------------------------------------------------------------------------

fn is_blob_column(table: &str, column: &str) -> bool {
    matches!(
        (table, column),
        ("photo", "blob" | "motion_blob" | "companion_blob")
            | ("document", "blob")
            | ("person", "avatar")
            | ("grouping", "cover")
            | ("locker_item_field", "value_blob")
    )
}

fn is_instant_column(table: &str, column: &str) -> bool {
    matches!(
        (table, column),
        ("reading", "at")
            | ("activity", "starts" | "ends")
            | ("photo", "taken_at" | "effective_at")
            | ("document", "file_created_at")
            | ("task", "done_at")
            | ("person", "last_touch_at")
            | ("locker_item", "last_used_at")
    )
}

pub(crate) fn to_sql(value: &Json) -> rusqlite::types::Value {
    match value {
        Json::Null => rusqlite::types::Value::Null,
        Json::Bool(flag) => rusqlite::types::Value::Integer(i64::from(*flag)),
        Json::Number(number) => number.as_i64().map_or_else(
            || rusqlite::types::Value::Real(number.as_f64().unwrap_or_default()),
            rusqlite::types::Value::Integer,
        ),
        Json::String(text) => rusqlite::types::Value::Text(text.clone()),
        other => rusqlite::types::Value::Text(other.to_string()),
    }
}

fn to_sql_for(table: &str, column: &str, value: &Json) -> rusqlite::types::Value {
    if let Json::String(text) = value {
        if crate::id::is_id_column(table, column)
            && let Some(bytes) = crate::id::try_parse_id_bytes(text)
        {
            return rusqlite::types::Value::Blob(bytes.to_vec());
        }
        if is_blob_column(table, column)
            && let Some(bytes) = blob::decode_hash(text)
        {
            return rusqlite::types::Value::Blob(bytes.to_vec());
        }
        if is_instant_column(table, column)
            && let Some(ms) = crate::clock::parse_iso_ms(text)
        {
            return rusqlite::types::Value::Integer(ms);
        }
    }
    to_sql(value)
}

/// Whether two values say the same thing: a number is a number however it was
/// spelled, and a missing value is a null.
pub fn same(left: Option<&Json>, right: Option<&Json>) -> bool {
    match (left.unwrap_or(&Json::Null), right.unwrap_or(&Json::Null)) {
        (Json::Number(a), Json::Number(b)) => a.as_f64() == b.as_f64(),
        (Json::Bool(a), Json::Number(b)) | (Json::Number(b), Json::Bool(a)) => {
            b.as_i64() == Some(i64::from(*a))
        }
        (a, b) => a == b,
    }
}

pub(super) fn scalar_update<T: Copy>(
    held: Option<T>,
    previous: Option<T>,
    incoming: T,
    agrees: impl Fn(Option<T>, Option<T>) -> bool,
) -> Option<T> {
    (agrees(held, previous) && !agrees(held, Some(incoming))).then_some(incoming)
}

/// The columns a row holds now, for the fields named, as JSON.
pub(crate) fn current(
    connection: &Connection,
    map: &SystemMap,
    id: &str,
) -> Result<Map<String, Json>> {
    let mut out = Map::new();
    let id_bytes = crate::id::parse_id_bytes(id)?;
    let title: String = connection
        .prepare_cached("SELECT title FROM entity WHERE id = ?1")?
        .query_row([id_bytes.as_slice()], |row| row.get(0))?;
    out.insert("title".to_owned(), Json::String(title));
    for child in map.children {
        out.insert(child.name.to_owned(), (child.read)(connection, id)?);
    }
    if map.fields.is_empty() {
        return Ok(out);
    }
    let host = map.kind.host();
    let columns = map
        .fields
        .iter()
        .map(|field| crate::log::quoted(field))
        .collect::<Vec<_>>()
        .join(", ");
    let select = format!(
        "SELECT {columns} FROM {} WHERE id = ?1",
        crate::log::quoted(host)
    );
    connection
        .prepare_cached(&select)?
        .query_row([id_bytes.as_slice()], |row| {
            for (index, field) in map.fields.iter().enumerate() {
                let value = match row.get_ref(index)? {
                    rusqlite::types::ValueRef::Null => Json::Null,
                    rusqlite::types::ValueRef::Blob(bytes) => {
                        if crate::id::is_id_column(host, field) {
                            Json::String(crate::id::format_id_bytes(bytes).map_err(|err| {
                                rusqlite::Error::FromSqlConversionFailure(
                                    index,
                                    rusqlite::types::Type::Blob,
                                    Box::new(err),
                                )
                            })?)
                        } else {
                            Json::String(blob::encode_hash(bytes))
                        }
                    }
                    rusqlite::types::ValueRef::Integer(number) => {
                        if is_instant_column(host, field) {
                            Json::String(crate::clock::format_iso_ms(number))
                        } else {
                            Json::from(number)
                        }
                    }
                    rusqlite::types::ValueRef::Real(number) => Json::from(number),
                    rusqlite::types::ValueRef::Text(text) => {
                        Json::String(String::from_utf8_lossy(text).into_owned())
                    }
                };
                out.insert((*field).to_owned(), value);
            }
            Ok(())
        })?;
    Ok(out)
}

// ---------------------------------------------------------------------------
// The origin and the source
// ---------------------------------------------------------------------------

/// An origin the vault already has: its id, its home and its label.
pub(super) struct KnownOrigin {
    pub id: String,
    pub fills: Option<String>,
    pub label: String,
    pub retired: bool,
}

/// The origin a pass names, if the vault has one: by the system's `ref`, else by the home the
/// input names (one home is filled by one origin, whatever ref a read gives it: a statement of
/// the same account, a calendar read again by a new phone).
pub(super) fn known_origin(
    connection: &Connection,
    system: &str,
    reference: &str,
    fills: Option<&str>,
) -> Result<Option<KnownOrigin>> {
    let read = |row: &rusqlite::Row<'_>| {
        Ok(KnownOrigin {
            id: crate::id::get_id(row, 0)?,
            fills: crate::id::get_opt_id(row, 1)?,
            label: row.get(2)?,
            retired: row.get::<_, Option<i64>>(3)?.is_some(),
        })
    };
    let by_ref = connection
        .query_row(
            "SELECT id, fills, label, retired_at FROM origin
              WHERE system = ?1 AND ref = ?2",
            [system, reference],
            read,
        )
        .optional()?;
    if by_ref.is_some() {
        return Ok(by_ref);
    }
    let Some(fills) = fills else {
        return Ok(None);
    };
    let Some(fills_bytes) = crate::id::try_parse_id_bytes(fills) else {
        return Ok(None);
    };
    Ok(connection
        .query_row(
            "SELECT id, fills, label, retired_at FROM origin
              WHERE system = ?1 AND fills = ?2",
            rusqlite::params![system, fills_bytes.as_slice()],
            read,
        )
        .optional()?)
}

/// Point an origin at its home: `fills` and the home's kind move together, as the table's check
/// and its key to `origin_system(code, fills_kind)` want.
fn set_home(connection: &Connection, origin: &str, home: &str) -> Result<()> {
    let origin_bytes = crate::id::parse_id_bytes(origin)?;
    let home_bytes = crate::id::parse_id_bytes(home)?;
    connection.execute(
        "UPDATE origin SET fills = ?2, fills_kind = (SELECT kind FROM entity WHERE id = ?2)
          WHERE id = ?1 AND fills IS NOT ?2",
        [origin_bytes.as_slice(), home_bytes.as_slice()],
    )?;
    Ok(())
}

/// A plain home for a follow that names none: an entity of the kind the system fills, titled by
/// the origin's label, when that kind is a container (a calendar, a folder, a project). Any other
/// kind (an account) needs its own fields, so the member names it or the map founds it.
fn found_container(
    ctx: &CommandCtx<'_, '_>,
    system: &SystemRow,
    label: &str,
    color: Option<&str>,
) -> Result<Option<String>> {
    let Some(kind) = system
        .fills_kind
        .as_deref()
        .and_then(crate::model::Kind::parse)
    else {
        return Ok(None);
    };
    if !kind.is_container() {
        return Ok(None);
    }
    let id = ctx.insert_entity(kind, label)?;
    let id_bytes = crate::id::parse_id_bytes(&id)?;
    ctx.connection().execute(
        "INSERT INTO grouping (id, kind, color) VALUES (?1, ?2, ?3)",
        rusqlite::params![id_bytes.as_slice(), kind.as_str(), color],
    )?;
    Ok(Some(id))
}

/// The first pass founds the container, titled `named(label)`; later passes keep it: the colour
/// follows the phone's, and so does the name unless the member renamed it (its title is no longer
/// what the phone last called it).
pub(crate) fn keep_home(
    ctx: &CommandCtx<'_, '_>,
    kind: crate::model::Kind,
    home: &Home<'_>,
    named: fn(&str) -> String,
) -> Result<String> {
    let connection = ctx.connection();
    let title = named(home.label);
    let Some(held) = home.fills else {
        let id = ctx.insert_entity(kind, &title)?;
        connection.execute(
            "INSERT INTO grouping (id, kind, color) VALUES (?1, ?2, ?3)",
            rusqlite::params![crate::id::parse_id_bytes(&id)?, kind.as_str(), home.color],
        )?;
        return Ok(id);
    };
    let bytes = crate::id::parse_id_bytes(held)?;
    if let Some(color) = home.color {
        connection.execute(
            "UPDATE grouping SET color = ?2 WHERE id = ?1 AND color IS NOT ?2",
            rusqlite::params![bytes, color],
        )?;
    }
    if let Some(was) = home.was
        && title != was
    {
        let now: Option<String> = connection
            .query_row("SELECT title FROM entity WHERE id = ?1", [bytes], |row| {
                row.get(0)
            })
            .optional()?;
        if now.is_some_and(|now| now != title && (now == was || now == named(was))) {
            crate::commands::entity::rename(ctx, held, &title)?;
        }
    }
    Ok(held.to_owned())
}

fn upsert_origin(ctx: &CommandCtx<'_, '_>, map: &SystemMap, input: &Json) -> Result<OriginRow> {
    let connection = ctx.connection();
    let system = system_row(connection, map.system)?.ok_or_else(|| VaultError::Invariant {
        context: format!(
            "`{}` is not an origin system, and a precondition said it was",
            map.system
        ),
    })?;
    let origin = input.get("origin").cloned().unwrap_or(Json::Null);
    let text = |key: &str| origin.get(key).and_then(Json::as_str).map(str::to_owned);
    let (reference, label) = (
        text("ref").unwrap_or_default(),
        text("label").unwrap_or_default(),
    );
    let fills = text("fills");
    let config = origin
        .get("config")
        .filter(|config| !config.is_null())
        .map(Json::to_string);
    // A system that names no device (a statement) is not a phone's: no phone is named anywhere.
    let device = if system.on_device {
        text("device_id")
    } else {
        None
    };
    if let Some(previous) = text("previous_ref") {
        if map.system != "files"
            || fills.is_some()
            || device.as_deref().is_none_or(|id| id.trim().is_empty())
            || known_origin(connection, map.system, &reference, None)?.is_some()
        {
            return Err(crate::error::VaultError::Refused {
                sentence: "That folder can’t be reconnected. Choose it again.".to_owned(),
            });
        }
        connection.execute(
            "UPDATE origin SET ref = ?2
              WHERE system = 'files' AND ref = ?1 AND retired_at IS NOT NULL
                AND device_id = ?3 AND device_id <> 'this-phone'
                AND EXISTS (SELECT 1 FROM entity WHERE id = origin.fills
                            AND kind = 'folder' AND deleted_at IS NULL)",
            rusqlite::params![previous, reference, device],
        )?;
    }
    let known = known_origin(connection, map.system, &reference, fills.as_deref())?;
    // A retired origin is reused by the same `ref`. It keeps its source links when the home stays
    // the same; choosing a new home below starts the mapping there and leaves old entities alone.
    let restart_at_new_home = known.as_ref().is_some_and(|known| {
        known.retired
            && known
                .fills
                .as_ref()
                .zip(fills.as_ref())
                .is_some_and(|(old, new)| old != new)
    });
    if let Some(known) = &known
        && !known.retired
        && known
            .fills
            .as_ref()
            .zip(fills.as_ref())
            .is_some_and(|(old, new)| old != new)
    {
        return Err(crate::error::VaultError::Refused {
            sentence: "That’s already connected somewhere else. Disconnect it first.".to_owned(),
        });
    }
    let label_was = known.as_ref().map(|known| known.label.clone());
    let id = if let Some(KnownOrigin { id, .. }) = known {
        let id_bytes = crate::id::parse_id_bytes(&id)?;
        if restart_at_new_home {
            // A stopped store starting over elsewhere has no source links in its former home.
            // Keep the entities and their member state there; only the retired source mapping is
            // discarded before this origin begins filling the new home.
            connection.execute(
                "DELETE FROM source WHERE origin_id = ?1",
                [id_bytes.as_slice()],
            )?;
        }
        connection.execute(
            // A cursor is the word of the install that wrote it: an origin another install takes
            // over (`device_id` changes) keeps none of the last one's (#1183).
            "UPDATE origin SET label = ?2,
                    config = COALESCE(?4, config),
                    cursor = CASE WHEN device_id IS ?3 THEN cursor END,
                    device_id = ?3, retired_at = NULL
              WHERE id = ?1
                AND (label IS NOT ?2 OR device_id IS NOT ?3 OR retired_at IS NOT NULL
                     OR config IS NOT COALESCE(?4, config))",
            rusqlite::params![id_bytes.as_slice(), label, device, config],
        )?;
        if let Some(home) = &fills {
            set_home(connection, &id, home)?;
        }
        id
    } else {
        let id = ctx.next_id();
        let id_bytes = crate::id::parse_id_bytes(&id)?;
        let fills_bytes = crate::id::parse_opt_id_bytes(fills.as_deref())?;
        connection.execute(
            "INSERT INTO origin (id, system, ref, label, device_id, fills, fills_kind, config, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, (SELECT kind FROM entity WHERE id = ?6), ?7, ?8)",
            rusqlite::params![
                id_bytes.as_slice(),
                map.system,
                reference,
                label,
                device,
                fills_bytes.as_ref().map(<[u8; 16]>::as_slice),
                config,
                ctx.now_ms
            ],
        )?;
        id
    };
    let id_bytes = crate::id::parse_id_bytes(&id)?;
    let held = |connection: &Connection| -> Result<(Option<String>, Option<String>)> {
        Ok(connection.query_row(
            "SELECT fills, device_id FROM origin WHERE id = ?1",
            [id_bytes.as_slice()],
            |row| Ok((crate::id::get_opt_id(row, 0)?, row.get(1)?)),
        )?)
    };
    let (mut fills, device) = held(connection)?;
    // The colour is a key of the palette (a lookup), or none.
    let color = origin
        .get("color")
        .and_then(Json::as_str)
        .map(str::trim)
        .filter(|color| {
            connection
                .query_row(
                    "SELECT 1 FROM vocab WHERE domain = 'palette' AND code = ?1",
                    [color],
                    |_| Ok(()),
                )
                .optional()
                .ok()
                .flatten()
                .is_some()
        });
    // A system that fills a kind of home has one, found by the map (it keeps it too: one
    // calendar of the vault per phone calendar, with the phone's colour) or, with no map to say,
    // a plain container of the kind.
    let made = if let Some(founds) = map.founds {
        Some(founds(
            ctx,
            &Home {
                origin: &id,
                fills: fills.as_deref(),
                was: label_was.as_deref(),
                label: &label,
                color,
            },
        )?)
    } else if fills.is_none() {
        found_container(ctx, &system, &label, color)?
    } else {
        None
    };
    if let Some(made) = made
        && fills.as_deref() != Some(made.as_str())
    {
        set_home(connection, &id, &made)?;
        fills = Some(made);
    }
    Ok(OriginRow { id, fills, device })
}

/// What one batch did.
#[derive(Default)]
struct Tally {
    added: usize,
    matched: usize,
    updated: usize,
    unchanged: usize,
    trashed: usize,
    forgotten: usize,
    /// Rows a returned record brought back from the trash it made.
    restored: usize,
    /// Rows a read that lost most of an origin's rows would have trashed, left alone.
    doubted: usize,
    /// Records the system's shape could not read (a time the zone skips).
    refused: usize,
    added_ids: std::collections::BTreeSet<String>,
    updated_ids: std::collections::BTreeSet<String>,
}

#[derive(Clone)]
struct Record {
    external_id: String,
    device_id: Option<String>,
    /// The size of the bytes the record names (`claims`), counted by the phone.
    size: Option<i64>,
    fields: Map<String, Json>,
}

/// A record's identity: its id at the source and the phone it is on.
type RecordKey = (String, Option<String>);

// A single, local Android contact is keyed by its raw row and an encoded
// display name. Only that last part changes on rename. Aggregated and
// account-backed keys do not have this identity rule.
fn android_local_row(key: &str) -> Option<&str> {
    let (row, name) = key.strip_prefix("lookup:0r")?.split_once('-')?;
    (!row.is_empty()
        && row.bytes().all(|b| b.is_ascii_digit())
        && name.bytes().all(|b| b.is_ascii_hexdigit()))
    .then_some(row)
}

fn keep_android_contact_keys(
    connection: &Connection,
    origin: &str,
    records: &mut [Record],
) -> Result<()> {
    let origin = crate::id::parse_id_bytes(origin)?;
    let mut unique = std::collections::HashMap::new();
    for (index, record) in records.iter().enumerate() {
        if let Some(row) = android_local_row(&record.external_id) {
            unique
                .entry(row.to_owned())
                .and_modify(|slot| *slot = None)
                .or_insert(Some(index));
        }
    }
    // In the source_key index, '.' immediately follows '-'. Use explicit
    // bounds for this row prefix so SQLite can reuse the same query plan
    // for every contact in a full address book scan.
    let mut keys = connection.prepare_cached(
        "SELECT coalesce(max(external_id) FILTER (WHERE gone_at IS NULL), max(external_id))
           FROM source WHERE origin_id = ?1 AND external_id >= ?2 AND external_id < ?3
            AND ifnull(device_id, '') = ?4
          HAVING count(*) = 1 OR count(*) FILTER (WHERE gone_at IS NULL) = 1",
    )?;
    for (row, index) in unique {
        let Some(index) = index else { continue };
        let record = &mut records[index];
        let Some(device) = record.device_id.as_deref().filter(|id| !id.is_empty()) else {
            continue;
        };
        let key: Option<String> = keys
            .query_row(
                rusqlite::params![
                    origin,
                    format!("lookup:0r{row}-"),
                    format!("lookup:0r{row}."),
                    device
                ],
                |found| found.get(0),
            )
            .optional()?;
        if let Some(key) = key.filter(|key| android_local_row(key).is_some()) {
            record.external_id = key;
        }
    }
    Ok(())
}

/// The records a command carries, and the ones its system could not read.
fn records_of(
    ctx: &CommandCtx<'_, '_>,
    map: &SystemMap,
    on_device: bool,
    input: &Json,
) -> Result<(Vec<Record>, Vec<RecordKey>)> {
    let (mut records, mut refused) = (Vec::new(), Vec::new());
    for raw in input
        .get("records")
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
    {
        let mut fields = raw
            .get("fields")
            .and_then(Json::as_object)
            .cloned()
            .unwrap_or_default();
        let record = Record {
            external_id: raw
                .get("external_id")
                .and_then(Json::as_str)
                .unwrap_or_default()
                .to_owned(),
            // A record names a device only for a system that names one (a statement line is an
            // account's, never a phone's: the `source` key refuses it too).
            device_id: raw
                .get("device_id")
                .and_then(Json::as_str)
                .filter(|_| on_device)
                .map(str::to_owned),
            size: raw.get("size").and_then(Json::as_i64),
            fields: Map::new(),
        };
        if (map.shape)(ctx, &mut fields).is_err() {
            refused.push((record.external_id, record.device_id));
            continue;
        }
        // What a record may state is what the vault holds, not what a phone
        // spelled: the check follows the shape.
        if let Some(unowned) = fields.keys().find(|name| !map.states(name)) {
            return Err(VaultError::InvalidInput {
                name: format!("fields.{unowned}"),
                detail: format!("`{}` does not state `{unowned}`", map.system),
            });
        }
        records.push(Record { fields, ..record });
    }
    Ok((records, refused))
}

/// A source row as a record finds it: its id, the row it follows (none for a
/// tombstone), what it last stated, and when the follower trashed the row for
/// its record's absence.
type SourceRow = (String, Option<String>, Json, Option<i64>);

// Never merge an unknown statement shape as an empty prior record. That would lose overrides.
fn statement_at(row: &rusqlite::Row<'_>, column: usize) -> rusqlite::Result<Json> {
    match row.get::<_, Option<i64>>(column + 1)? {
        None => Ok(Json::Null),
        Some(1) => serde_json::from_str(&row.get::<_, String>(column)?).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                column,
                rusqlite::types::Type::Text,
                Box::new(error),
            )
        }),
        Some(other) => Err(rusqlite::Error::FromSqlConversionFailure(
            column + 1,
            rusqlite::types::Type::Integer,
            format!("unsupported source statement shape {other}").into(),
        )),
    }
}

fn source_of(connection: &Connection, origin: &str, record: &Record) -> Result<Option<SourceRow>> {
    let origin_bytes = crate::id::parse_id_bytes(origin)?;
    Ok(connection
        .prepare_cached(
            "SELECT id, entity_id, stated, stated_shape, gone_at FROM source
              WHERE origin_id = ?1 AND external_id = ?2 AND ifnull(device_id, '') = ?3",
        )?
        .query_row(
            rusqlite::params![
                origin_bytes.as_slice(),
                record.external_id,
                record.device_id.as_deref().unwrap_or("")
            ],
            |row| {
                Ok((
                    crate::id::get_id(row, 0)?,
                    crate::id::get_opt_id(row, 1)?,
                    statement_at(row, 2)?,
                    row.get(4)?,
                ))
            },
        )
        .optional()?)
}

/// Write the fields to a row: the title on the entity, the rest on the kind's
/// own table; then touch it.
pub(super) fn write_fields(
    ctx: &CommandCtx<'_, '_>,
    map: &SystemMap,
    id: &str,
    fields: &[(&str, &Json)],
) -> Result<()> {
    if fields.is_empty() {
        return Ok(());
    }
    let connection = ctx.connection();
    let host = map.kind.host();
    let id_bytes = crate::id::parse_id_bytes(id)?;
    // The kind's own columns go in ONE statement: a table's CHECKs judge the row after the
    // statement, so fields that only hold together (a task's status and the date it was done,
    // its rule and its due) are never seen half-written.
    let mut columns: Vec<(&str, rusqlite::types::Value)> = Vec::new();
    for (name, value) in fields {
        if *name == "title" {
            connection.execute(
                "UPDATE entity SET title = ?2 WHERE id = ?1",
                rusqlite::params![id_bytes.as_slice(), value.as_str().unwrap_or_default()],
            )?;
        } else {
            columns.push((name, to_sql_for(host, name, value)));
        }
    }
    if !columns.is_empty() {
        let sets = columns
            .iter()
            .enumerate()
            .map(|(index, (name, _))| format!("{} = ?{}", crate::log::quoted(name), index + 2))
            .collect::<Vec<_>>()
            .join(", ");
        let mut values: Vec<rusqlite::types::Value> =
            vec![rusqlite::types::Value::Blob(id_bytes.to_vec())];
        values.extend(columns.into_iter().map(|(_, value)| value));
        connection.execute(
            &format!(
                "UPDATE {} SET {sets} WHERE id = ?1",
                crate::log::quoted(host)
            ),
            rusqlite::params_from_iter(values),
        )?;
    }
    (map.settle)(ctx, id)?;
    ctx.touch(id)
}

fn add(
    ctx: &CommandCtx<'_, '_>,
    map: &SystemMap,
    origin: &OriginRow,
    record: &Record,
    new_home: Option<&str>,
    edited_from: Option<&str>,
) -> Result<String> {
    let mut inherited = None;
    if let Some(source) = edited_from {
        let source = current(ctx.connection(), map, source)?;
        let mut rendition = record.clone();
        for name in [
            "title",
            "taken_at",
            "effective_at",
            "offset_min",
            "lat",
            "lon",
        ] {
            if let Some(value) = source.get(name) {
                rendition.fields.insert(name.to_owned(), value.clone());
            }
        }
        inherited = Some(rendition);
    }
    let record = inherited.as_ref().unwrap_or(record);
    // A kind that may not be named (a reading) states no title: the row's is empty, and the
    // table says whether that is allowed.
    let title = record
        .fields
        .get("title")
        .and_then(Json::as_str)
        .unwrap_or_default();
    // The row sits in the home the origin fills when the kind may sit in a home of that kind
    // (`home_shape`: an event in a calendar, a document in a folder, a task in a project); a kind
    // the origin's home is not the home of (a line of an account) reads it in its defaults.
    let home = match new_home.or(origin.fills.as_deref()) {
        Some(home) => match crate::id::try_parse_id_bytes(home) {
            Some(home_bytes) => ctx
                .connection()
                .query_row(
                    "SELECT 1 FROM home_shape h JOIN entity e ON e.kind = h.home_kind
                      WHERE h.kind = ?1 AND e.id = ?2",
                    rusqlite::params![map.kind.as_str(), home_bytes.as_slice()],
                    |_| Ok(()),
                )
                .optional()?
                .map(|()| home),
            None => None,
        },
        None => None,
    };
    let id = ctx.insert_entity_under(map.kind, title, home)?;
    let id_bytes = crate::id::parse_id_bytes(&id)?;
    let host = map.kind.host();
    let mut columns: Vec<(&str, rusqlite::types::Value)> = record
        .fields
        .iter()
        .filter(|(name, _)| *name != "title" && map.child(name).is_none())
        .map(|(name, value)| (name.as_str(), to_sql_for(host, name, value)))
        .collect();
    if host == "activity" {
        columns.push(("kind", map.kind.as_str().to_owned().into()));
        columns.push((
            "is_exercise",
            i64::from(map.kind == crate::model::Kind::Workout).into(),
        ));
    }
    for (column, value) in (map.defaults)(ctx.connection(), origin)? {
        if !columns.iter().any(|(given, _)| *given == column) {
            columns.push((column, value));
        }
    }
    let names = columns
        .iter()
        .map(|(name, _)| crate::log::quoted(name))
        .collect::<Vec<_>>();
    let marks = (0..columns.len())
        .map(|index| format!("?{}", index + 2))
        .collect::<Vec<_>>();
    let mut values: Vec<rusqlite::types::Value> =
        vec![rusqlite::types::Value::Blob(id_bytes.to_vec())];
    values.extend(columns.into_iter().map(|(_, value)| value));
    ctx.connection().execute(
        &format!(
            "INSERT INTO {} (id{}{}) VALUES (?1{}{})",
            crate::log::quoted(map.kind.host()),
            if names.is_empty() { "" } else { ", " },
            names.join(", "),
            if marks.is_empty() { "" } else { ", " },
            marks.join(", ")
        ),
        rusqlite::params_from_iter(values),
    )?;
    if let Some(source) = edited_from {
        ctx.connection().execute(
            "UPDATE photo SET edited_from=?2, place_id=(SELECT place_id FROM photo WHERE id=?2) WHERE id=?1",
            rusqlite::params![id_bytes.as_slice(), crate::id::parse_id_bytes(source)?.as_slice()],
        )?;
    }
    (map.settle)(ctx, &id)?;
    merge_children(ctx, map, &id, None, &record.fields)?;
    Ok(id)
}

/// Apply the children a record states to a row. Returns whether anything changed.
fn merge_children(
    ctx: &CommandCtx<'_, '_>,
    map: &SystemMap,
    id: &str,
    stated: Option<&Json>,
    fields: &Map<String, Json>,
) -> Result<bool> {
    let mut changed = false;
    for (name, new) in fields {
        let Some(child) = map.child(name) else {
            continue;
        };
        let before = stated.and_then(|stated| stated.get(name.as_str()));
        if before.is_none_or(|before| !map.agree(name, Some(before), Some(new))) {
            changed |= (child.merge)(ctx, id, before, new)?;
        }
    }
    if changed {
        ctx.touch(id)?;
    }
    Ok(changed)
}

/// The fields of a record as the source link keeps them: each child that notes something
/// ([`Child::stamp`]) carries its note. `stated` is what the link kept before (`None` for a
/// record the link is new for).
fn statement_fields(
    connection: &Connection,
    map: &SystemMap,
    id: &str,
    stated: Option<&Json>,
    fields: &Map<String, Json>,
) -> Result<Map<String, Json>> {
    let mut out = fields.clone();
    for (name, value) in fields {
        let Some(stamp) = map.child(name).and_then(|child| child.stamp) else {
            continue;
        };
        let before = stated.and_then(|stated| stated.get(name.as_str()));
        // The same test `merge_children` makes: a child that agrees was not merged.
        let merged = before.is_none_or(|before| !map.agree(name, Some(before), Some(value)));
        out.insert(name.clone(), stamp(connection, id, before, value, merged)?);
    }
    Ok(out)
}

fn link(
    ctx: &CommandCtx<'_, '_>,
    map: &SystemMap,
    origin: &OriginRow,
    record: &Record,
    entity_id: &str,
) -> Result<()> {
    // The owner is nobody's record: no source ever names them.
    if entity::is_self(ctx.connection(), entity_id)? {
        return Err(VaultError::Invariant {
            context: "a source never names the vault's owner".to_owned(),
        });
    }
    let stated = Json::Object(statement_fields(
        ctx.connection(),
        map,
        entity_id,
        None,
        &record.fields,
    )?);
    let source_id_bytes = crate::id::parse_id_bytes(&ctx.next_id())?;
    let origin_id_bytes = crate::id::parse_id_bytes(&origin.id)?;
    let entity_id_bytes = crate::id::parse_id_bytes(entity_id)?;
    ctx.connection().execute(
        "INSERT INTO source (stated_shape, id, origin_id, system, external_id, device_id, entity_id, entity_kind,
                             stated, stated_title, seen_at)
         VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        rusqlite::params![
            source_id_bytes.as_slice(),
            origin_id_bytes.as_slice(),
            map.system,
            record.external_id,
            record.device_id,
            entity_id_bytes.as_slice(),
            map.kind.as_str(),
            stated.to_string(),
            stated_title(&stated),
            ctx.now_ms
        ],
    )?;
    Ok(())
}

/// Claim the bytes a record names, at the size the phone counted, in this
/// command's own commit: nothing between staging and naming leaves them
/// unreferenced for a collector to take.
fn claim(ctx: &CommandCtx<'_, '_>, map: &SystemMap, record: &Record) -> Result<()> {
    let Some(hash) = map
        .claims
        .and_then(|field| record.fields.get(field))
        .and_then(Json::as_str)
    else {
        return Ok(());
    };
    if let Some(size) = record.size {
        blob::stage(ctx.connection(), hash, size)?;
    }
    Ok(())
}

/// Whether every match key of the map is stated by the record.
fn matchable(map: &SystemMap, record: &Record) -> bool {
    !map.match_on.is_empty()
        && map
            .match_on
            .iter()
            .all(|key| record.fields.contains_key(key.field()))
}

fn vault_match_secret(connection: &Connection) -> Result<[u8; 32]> {
    let raw: Vec<u8> =
        connection.query_row("SELECT match_secret FROM vault WHERE id = 1", [], |r| {
            r.get(0)
        })?;
    <[u8; 32]>::try_from(raw.as_slice()).map_err(|_| VaultError::Invariant {
        context: "vault.match_secret is not 32 bytes".to_owned(),
    })
}

fn normalize_contact_point(kind: &str, value: &str) -> Option<String> {
    if !matches!(kind, "email" | "phone") {
        return None;
    }
    let norm = crate::commands::contact_point::reach_key(kind, value);
    if norm.is_empty() || crate::commands::contact_point::invalid_value(kind, &norm).is_some() {
        return None;
    }
    Some(format!("{kind}:{norm}"))
}

/// Extract normalized `(kind:value)` qualifying contact points (phone or email) from a JSON
/// `points` array on a person record or stated payload.
fn person_contact_points(fields: &serde_json::Map<String, Json>) -> Vec<String> {
    let mut out = BTreeSet::new();
    let Some(points) = fields.get("points").and_then(Json::as_array) else {
        return Vec::new();
    };
    for point in points {
        let Some(obj) = point.as_object() else {
            continue;
        };
        let kind = obj.get("kind").and_then(Json::as_str).unwrap_or_default();
        let value = obj.get("value").and_then(Json::as_str).unwrap_or_default();
        if let Some(norm) = normalize_contact_point(kind, value) {
            out.insert(norm);
        }
    }
    out.into_iter().collect()
}

/// Compute versioned, vault-keyed BLAKE3 suppression/matching fingerprints for a record or
/// stated payload. For `Kind::Person`, produces one fingerprint per qualifying `(name, contact_point)`
/// pair (order-independent across reordered numbers/emails; empty for bare-name-only contacts).
fn compute_fingerprints(
    secret: &[u8; 32],
    map: &SystemMap,
    fields: &serde_json::Map<String, Json>,
) -> Vec<[u8; 32]> {
    if map.kind == crate::model::Kind::Person {
        let Some(title) = fields
            .get("title")
            .and_then(Json::as_str)
            .map(|t| t.trim().to_lowercase())
            .filter(|t| !t.is_empty())
        else {
            return Vec::new();
        };
        let points = person_contact_points(fields);
        return points
            .into_iter()
            .map(|pt| {
                let input = format!("fp:v1:person:{title}:{pt}");
                *blake3::keyed_hash(secret, input.as_bytes()).as_bytes()
            })
            .collect();
    }
    if map.match_on.is_empty() {
        return Vec::new();
    }
    let mut parts = Vec::with_capacity(map.match_on.len());
    for key in map.match_on {
        let Some(val) = fields.get(key.field()) else {
            return Vec::new();
        };
        if val.is_null() {
            return Vec::new();
        }
        let norm = match key {
            Match::Title => val.as_str().map(|s| s.trim().to_lowercase()),
            Match::Minute(_) => val.as_str().map(|s| s.chars().take(16).collect::<String>()),
            Match::Second(_) => val.as_str().map(|s| s.chars().take(19).collect::<String>()),
            Match::Column(_) => Some(match val {
                Json::String(s) => s.clone(),
                other => other.to_string(),
            }),
        };
        let Some(norm) = norm.filter(|s| !s.is_empty()) else {
            return Vec::new();
        };
        parts.push(format!("{}={norm}", key.field()));
    }
    let input = format!("fp:v1:{}:{}", map.system, parts.join("|"));
    vec![*blake3::keyed_hash(secret, input.as_bytes()).as_bytes()]
}

/// Convert every `source` row linked to `entity_id_bytes` into a plaintext-free tombstone in
/// the same transaction as entity purge, storing only vault-keyed `source_fingerprint` entries
/// for replacement-phone suppression.
pub(crate) fn tombstone_sources_for_entity(
    connection: &Connection,
    entity_id_bytes: &[u8; 16],
) -> Result<()> {
    let secret = vault_match_secret(connection)?;
    type EntitySourceRow = (Vec<u8>, String, Option<String>, Json);
    let rows: Vec<EntitySourceRow> = connection
        .prepare(
            "SELECT id, system, entity_kind, stated, stated_shape FROM source WHERE entity_id = ?1",
        )?
        .query_map([entity_id_bytes.as_slice()], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, statement_at(row, 3)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    if rows.is_empty() {
        return Ok(());
    }
    let mut insert_fp = connection.prepare_cached(
        "INSERT OR IGNORE INTO source_fingerprint (source_id, fingerprint) VALUES (?1, ?2)",
    )?;
    let mut clear_source = connection.prepare_cached(
        "UPDATE source
            SET entity_id = NULL, entity_kind = NULL, stated_shape = NULL, stated = NULL, stated_title = NULL, gone_at = NULL
          WHERE id = ?1",
    )?;
    for (source_id, system, entity_kind, stated_raw) in rows {
        if let Some(map) = super::systems::SYSTEMS
            .iter()
            .find(|m| m.system == system && entity_kind.as_deref() == Some(m.kind.as_str()))
            && let Json::Object(fields) = stated_raw
        {
            for fp in compute_fingerprints(&secret, map, &fields) {
                insert_fp.execute(rusqlite::params![source_id.as_slice(), fp.as_slice()])?;
            }
        }
        clear_source.execute([source_id.as_slice()])?;
    }
    Ok(())
}

const MATCH_PERSON: &str = "SELECT e.id FROM entity e INDEXED BY entity_by_title_nocase
    WHERE e.kind = 'person' AND e.deleted_at IS NULL
      AND e.title = ?1 COLLATE NOCASE
      AND e.id IS NOT (SELECT self_id FROM vault)
      AND EXISTS (SELECT 1 FROM source s WHERE s.entity_id = e.id
                  AND s.origin_id = ?2 AND s.device_id <> ?3)
      AND NOT EXISTS (SELECT 1 FROM source s WHERE s.entity_id = e.id
                      AND s.origin_id = ?2 AND s.device_id = ?3)";

const MATCH_PHOTO: &str = "SELECT e.id
     FROM entity e
     JOIN photo p INDEXED BY photo_by_taken_dims ON p.id = e.id
    WHERE p.taken_at = ?1 AND p.width = ?2 AND p.height = ?3
      AND e.kind = 'photo' AND e.deleted_at IS NULL
      AND e.id IS NOT (SELECT self_id FROM vault)
      AND EXISTS (SELECT 1 FROM source s WHERE s.entity_id = e.id
                  AND s.origin_id = ?4 AND s.device_id <> ?5)
      AND NOT EXISTS (
          SELECT 1 FROM source s2
           WHERE s2.entity_id = e.id
             AND s2.origin_id = ?4
             AND s2.device_id = ?5
      )
    LIMIT 2";

const MATCH_TOMBSTONE: &str = "SELECT source_id
     FROM source_fingerprint INDEXED BY source_fingerprint_by_fp
    WHERE fingerprint = ?1 AND origin_id = ?2 AND device_id < ?3
    UNION ALL
    SELECT source_id
     FROM source_fingerprint INDEXED BY source_fingerprint_by_fp
    WHERE fingerprint = ?1 AND origin_id = ?2 AND device_id > ?3
    LIMIT 2";

fn live_match_sql(map: &SystemMap) -> String {
    let host = map.kind.host();
    let mut clauses = Vec::new();
    for (offset, key) in map.match_on.iter().enumerate() {
        let at = offset + 3;
        clauses.push(match key {
            Match::Title => format!("e.title = ?{at} COLLATE NOCASE"),
            Match::Column(name) => format!("k.{} IS ?{at}", crate::log::quoted(name)),
            Match::Minute(name) => {
                if is_instant_column(host, name) {
                    format!(
                        "(k.{} / 60000) IS (?{at} / 60000)",
                        crate::log::quoted(name)
                    )
                } else {
                    format!(
                        "substr(k.{}, 1, 16) IS substr(?{at}, 1, 16)",
                        crate::log::quoted(name)
                    )
                }
            }
            Match::Second(name) => {
                if is_instant_column(host, name) {
                    format!("(k.{} / 1000) IS (?{at} / 1000)", crate::log::quoted(name))
                } else {
                    format!(
                        "substr(k.{}, 1, 19) IS substr(?{at}, 1, 19)",
                        crate::log::quoted(name)
                    )
                }
            }
        });
    }
    // Without statistics SQLite can walk the entire live kind before testing the match key.
    let table = crate::log::quoted(host);
    let from = match map.match_on {
        [Match::Title] => format!("entity e INDEXED BY entity_by_title_nocase JOIN {table} k"),
        [Match::Column("blob")] => format!("{table} k CROSS JOIN entity e"),
        _ => format!("entity e JOIN {table} k"),
    };
    format!(
        "SELECT e.id FROM {from} ON k.id = e.id
          WHERE e.kind = ?1 AND e.deleted_at IS NULL
            AND NOT EXISTS (SELECT 1 FROM source s WHERE s.entity_id = e.id
                              AND s.origin_id IN (SELECT id FROM origin WHERE retired_at IS NULL)
                              AND (?2 IS NULL OR s.device_id IS NULL OR s.device_id = ?2))
            AND e.id IS NOT (SELECT self_id FROM vault)
            AND {}
          LIMIT 2",
        clauses.join(" AND ")
    )
}

/// Conservative cross-device matching for an unseen record:
/// - Never matches when the incoming batch itself has bilateral ambiguity.
/// - For `Kind::Person`: never auto-merges into hand-created people or on bare name alone;
///   only re-links a replacement phone's contact to a unique (`len == 1`) same-origin prior-device
///   person sharing normalized name and at least one normalized phone or email.
/// - For all other kinds: requires a unique (`len == 1`) non-owner candidate.
fn match_existing(
    connection: &Connection,
    map: &SystemMap,
    origin: &OriginRow,
    record: &Record,
    ambiguous_in_batch: bool,
) -> Result<Option<String>> {
    if ambiguous_in_batch || !matchable(map, record) {
        return Ok(None);
    }
    if map.kind == crate::model::Kind::Person {
        let Some(device_id) = record.device_id.as_deref() else {
            return Ok(None);
        };
        let Some(title) = record
            .fields
            .get("title")
            .and_then(Json::as_str)
            .map(str::trim)
            .filter(|t| !t.is_empty())
        else {
            return Ok(None);
        };
        let incoming_points: BTreeSet<String> =
            person_contact_points(&record.fields).into_iter().collect();
        if incoming_points.is_empty() {
            return Ok(None);
        }
        let origin_bytes = crate::id::parse_id_bytes(&origin.id)?;
        let mut people = connection.prepare_cached(MATCH_PERSON)?;
        let candidates = people.query_map(
            rusqlite::params![title, origin_bytes.as_slice(), device_id],
            |row| crate::id::get_id(row, 0),
        )?;
        let mut points = connection
            .prepare_cached("SELECT kind, value FROM contact_point WHERE person_id = ?1")?;
        let mut matched = None;
        for id in candidates {
            let id = id?;
            let id_bytes = crate::id::parse_id_bytes(&id)?;
            let mut rows = points.query([id_bytes.as_slice()])?;
            while let Some(row) = rows.next()? {
                if normalize_contact_point(&row.get::<_, String>(0)?, &row.get::<_, String>(1)?)
                    .is_some_and(|point| incoming_points.contains(&point))
                {
                    if matched.replace(id).is_some() {
                        return Ok(None);
                    }
                    break;
                }
            }
        }
        return Ok(matched);
    }
    let host = map.kind.host();
    let mut values: Vec<rusqlite::types::Value> = vec![
        map.kind.as_str().to_owned().into(),
        record.device_id.clone().into(),
    ];
    for key in map.match_on {
        let value = match key {
            Match::Title => to_sql(&record.fields[key.field()]),
            Match::Column(name) | Match::Minute(name) | Match::Second(name) => {
                to_sql_for(host, name, &record.fields[*name])
            }
        };
        values.push(value);
    }
    let sql = live_match_sql(map);
    let mut candidates = connection
        .prepare_cached(&sql)?
        .query_map(rusqlite::params_from_iter(values), |row| {
            crate::id::get_id(row, 0)
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    match candidates.len() {
        0 => {}
        1 => return Ok(candidates.pop()),
        _ => return Ok(None),
    }
    // Cross-device fallback for edited photos whose blob hash changed: match unique live
    // same-origin photo from a prior device sharing exact taken_at + width + height.
    if map.kind == crate::model::Kind::Photo
        && let Some(device_id) = record.device_id.as_deref()
        && let Some(taken_raw) = record.fields.get("taken_at").filter(|v| !v.is_null())
        && let Some(width) = record.fields.get("width").and_then(Json::as_i64)
        && let Some(height) = record.fields.get("height").and_then(Json::as_i64)
    {
        let taken_sql = to_sql_for("photo", "taken_at", taken_raw);
        let origin_bytes = crate::id::parse_id_bytes(&origin.id)?;
        let mut candidates: Vec<String> = connection
            .prepare_cached(MATCH_PHOTO)?
            .query_map(
                rusqlite::params![taken_sql, width, height, origin_bytes.as_slice(), device_id],
                |row| crate::id::get_id(row, 0),
            )?
            .collect::<rusqlite::Result<_>>()?;
        return Ok(if candidates.len() == 1 {
            candidates.pop()
        } else {
            None
        });
    }
    Ok(None)
}

/// Match a replacement phone's record against a purged source tombstone using vault-keyed
/// `source_fingerprint` entries (zero plaintext stored on tombstones). Refuses ambiguous matches.
fn match_tombstone(
    connection: &Connection,
    map: &SystemMap,
    origin: &OriginRow,
    record: &Record,
    ambiguous_in_batch: bool,
) -> Result<Option<String>> {
    if ambiguous_in_batch || !matchable(map, record) {
        return Ok(None);
    }
    let secret = vault_match_secret(connection)?;
    let fps = compute_fingerprints(&secret, map, &record.fields);
    if fps.is_empty() {
        return Ok(None);
    }
    unique_tombstone(
        connection,
        &fps,
        crate::id::parse_id_bytes(&origin.id)?,
        record.device_id.as_deref(),
    )
}

fn unique_tombstone(
    connection: &Connection,
    fps: &[[u8; 32]],
    origin: [u8; 16],
    device: Option<&str>,
) -> Result<Option<String>> {
    let mut matched = None;
    let device = device.unwrap_or_default();
    let mut stmt = connection.prepare_cached(MATCH_TOMBSTONE)?;
    for fp in fps {
        let rows = stmt.query_map(
            rusqlite::params![fp.as_slice(), origin.as_slice(), device],
            |row| crate::id::get_id(row, 0),
        )?;
        for row in rows {
            let id = row?;
            if matched.as_ref().is_some_and(|prior| prior != &id) {
                return Ok(None);
            }
            matched = Some(id);
        }
    }
    Ok(matched)
}

/// Whether the member changed any field the source last stated of a row.
fn edited(connection: &Connection, map: &SystemMap, id: &str, stated: &Json) -> Result<bool> {
    let now = current(connection, map, id)?;
    Ok(stated
        .as_object()
        .into_iter()
        .flatten()
        .any(|(name, said)| !map.agree(name, now.get(name.as_str()), Some(said))))
}

/// A pass read a record that changes nothing about its source link. `seen_at` is when the link
/// last changed (it was made, re-pointed or re-stated), and the only readers that need more are
/// a statement's: Money's "last import" is the newest line a statement spoke of, so an import of
/// the same statement again still dates it. A phone store's pass is not an event anyone reads, so
/// an unchanged record there writes nothing.
fn spoke_of(ctx: &CommandCtx<'_, '_>, map: &SystemMap, source_id: &str) -> Result<()> {
    if map.system == "statement" {
        let source_id_bytes = crate::id::parse_id_bytes(source_id)?;
        ctx.connection().execute(
            "UPDATE source SET seen_at = ?2 WHERE id = ?1",
            rusqlite::params![source_id_bytes.as_slice(), ctx.now_ms],
        )?;
    }
    Ok(())
}

fn matches_member_trash(
    connection: &Connection,
    map: &SystemMap,
    origin: &OriginRow,
    record: &Record,
    ambiguous_in_batch: bool,
) -> Result<bool> {
    let Some(device) = record.device_id.as_deref() else {
        return Ok(false);
    };
    if ambiguous_in_batch || !matchable(map, record) {
        return Ok(false);
    }
    let mut query = connection.prepare_cached(
        "SELECT s.stated, s.stated_shape FROM source s INDEXED BY source_key
          CROSS JOIN entity e ON e.id = s.entity_id
          WHERE s.origin_id = ?1 AND s.external_id = ?2 AND s.device_id <> ?3
            AND s.entity_kind = ?4 AND e.deleted_at IS NOT NULL
            AND e.deleted_at IS NOT s.gone_at LIMIT 2",
    )?;
    let mut rows = query.query(rusqlite::params![
        crate::id::parse_id_bytes(&origin.id)?.as_slice(),
        record.external_id,
        device,
        map.kind.as_str(),
    ])?;
    let Some(row) = rows.next()? else {
        return Ok(false);
    };
    let prior = statement_at(row, 0)?;
    let Some(fields) = prior.as_object() else {
        return Ok(false);
    };
    if rows.next()?.is_some() {
        return Ok(false);
    }
    let secret = vault_match_secret(connection)?;
    let previous = compute_fingerprints(&secret, map, fields);
    Ok(compute_fingerprints(&secret, map, &record.fields)
        .iter()
        .any(|key| previous.contains(key)))
}

fn merge_record(
    ctx: &CommandCtx<'_, '_>,
    map: &SystemMap,
    origin: &OriginRow,
    record: &Record,
    tally: &mut Tally,
    new_home: Option<&str>,
    ambiguous_in_batch: bool,
) -> Result<()> {
    let connection = ctx.connection();
    let Some((source_id, entity_id, stated, gone_at)) = source_of(connection, &origin.id, record)?
    else {
        if map.system == "camera_roll"
            && let Some(reference) = record.external_id.strip_suffix("#camera")
        {
            let original = Record {
                external_id: reference.to_owned(),
                ..record.clone()
            };
            if let Some((_, Some(id), _, _)) = source_of(connection, &origin.id, &original)?
                && current(connection, map, &id)?.get("blob") == record.fields.get("blob")
            {
                link(ctx, map, origin, record, &id)?;
                tally.matched += 1;
                return Ok(());
            }
        }
        // A record the vault has not seen: match it conservatively to a prior-device row first,
        // then to another phone's tombstone fingerprint, and only then add one.
        if let Some(id) = match_existing(connection, map, origin, record, ambiguous_in_batch)? {
            let held = current(connection, map, &id)?;
            // The row is the member's, so what it holds stands; a blank takes
            // the source's word.
            let blanks: Vec<(&str, &Json)> = record
                .fields
                .iter()
                .filter(|(name, value)| {
                    map.child(name).is_none()
                        && !value.is_null()
                        && held.get(name.as_str()).is_none_or(Json::is_null)
                })
                .map(|(name, value)| (name.as_str(), value))
                .collect();
            write_fields(ctx, map, &id, &blanks)?;
            let children_changed = merge_children(ctx, map, &id, None, &record.fields)?;
            if !blanks.is_empty() || children_changed {
                tally.updated_ids.insert(id.clone());
            }
            let id_bytes = crate::id::parse_id_bytes(&id)?;
            connection.execute(
                "DELETE FROM source WHERE entity_id = ?1 AND origin_id = ?2",
                [
                    id_bytes.as_slice(),
                    crate::id::parse_id_bytes(&origin.id)?.as_slice(),
                ],
            )?;
            link(ctx, map, origin, record, &id)?;
            tally.matched += 1;
        } else if matches_member_trash(connection, map, origin, record, ambiguous_in_batch)? {
            tally.unchanged += 1;
        } else if let Some(tombstone) =
            match_tombstone(connection, map, origin, record, ambiguous_in_batch)?
        {
            // The row this record is was purged: the tombstone now answers to
            // this phone's id, keeps zero plaintext, and refreshes its keyed fingerprints.
            let tombstone_bytes = crate::id::parse_id_bytes(&tombstone)?;
            connection.execute(
                "UPDATE source SET external_id = ?2, device_id = ?3, seen_at = ?4
                  WHERE id = ?1",
                rusqlite::params![
                    tombstone_bytes.as_slice(),
                    record.external_id,
                    record.device_id,
                    ctx.now_ms
                ],
            )?;
            let secret = vault_match_secret(connection)?;
            let mut insert_fp = connection.prepare_cached(
                "INSERT OR IGNORE INTO source_fingerprint (source_id, fingerprint) VALUES (?1, ?2)",
            )?;
            for fp in compute_fingerprints(&secret, map, &record.fields) {
                insert_fp.execute(rusqlite::params![tombstone_bytes.as_slice(), fp.as_slice()])?;
            }
            tally.unchanged += 1;
        } else {
            let edited_from = if map.system == "camera_roll" {
                let camera = Record {
                    external_id: format!("{}#camera", record.external_id),
                    ..record.clone()
                };
                source_of(connection, &origin.id, &camera)?.and_then(|(_, entity, _, _)| entity)
            } else {
                None
            };
            let id = add(ctx, map, origin, record, new_home, edited_from.as_deref())?;
            link(ctx, map, origin, record, &id)?;
            tally.added += 1;
            tally.added_ids.insert(id);
        }
        return Ok(());
    };
    // A tombstone: the row was purged, and the source never takes another.
    let Some(entity_id) = entity_id else {
        spoke_of(ctx, map, &source_id)?;
        tally.unchanged += 1;
        return Ok(());
    };
    let held = entity::require(connection, &entity_id)?;
    let mut restored = false;
    if held.deleted_at.is_some() {
        // The trash this follower made for the record's absence is undone by the
        // record's return, if the member has not touched the row since. The trash
        // the member made stands, and the statement is left where it was so a
        // restore finds a row that still compares as untouched.
        if map.gone == Gone::Mark
            || gone_at.map(crate::clock::format_iso_ms) != held.deleted_at
            || edited(connection, map, &entity_id, &stated)?
        {
            if map.gone == Gone::Mark && gone_at.is_some() {
                let source_id_bytes = crate::id::parse_id_bytes(&source_id)?;
                connection.execute(
                    "UPDATE source SET gone_at = NULL WHERE id = ?1",
                    [source_id_bytes.as_slice()],
                )?;
            }
            spoke_of(ctx, map, &source_id)?;
            tally.unchanged += 1;
            return Ok(());
        }
        entity::restore_one(ctx, &entity_id)?;
        restored = true;
        tally.restored += 1;
    }
    let now = current(connection, map, &entity_id)?;
    if map.system == "camera_roll"
        && ["blob", "motion_blob"]
            .into_iter()
            .any(|name| !same(now.get(name), record.fields.get(name)))
    {
        let hash = record
            .fields
            .get("blob")
            .and_then(Json::as_str)
            .unwrap_or_default();
        let hash = blob::require_hash("blob", hash)?;
        let motion = record
            .fields
            .get("motion_blob")
            .and_then(Json::as_str)
            .map(|hash| blob::require_hash("motion_blob", hash))
            .transpose()?;
        let ancestor: Option<String> = connection.query_row(
            "WITH RECURSIVE lineage(id,edited_from,blob,motion_blob) AS (
                SELECT id,edited_from,blob,motion_blob FROM photo WHERE id=?1
                UNION ALL
                SELECT p.id,p.edited_from,p.blob,p.motion_blob FROM photo p JOIN lineage l ON p.id=l.edited_from
             ) SELECT id FROM lineage WHERE blob=?2 AND motion_blob IS ?3 LIMIT 1",
            rusqlite::params![crate::id::parse_id_bytes(&entity_id)?.as_slice(), hash.as_slice(), motion.as_ref().map(<[u8;32]>::as_slice)],
            |row| crate::id::get_id(row, 0),
        ).optional()?;
        let target = if let Some(id) = ancestor {
            tally.matched += 1;
            id
        } else {
            let id = add(ctx, map, origin, record, new_home, Some(&entity_id))?;
            tally.added += 1;
            tally.added_ids.insert(id.clone());
            id
        };
        let statement = Json::Object(statement_fields(
            connection,
            map,
            &target,
            None,
            &record.fields,
        )?);
        connection.execute(
            "UPDATE source SET entity_id=?2,stated_shape=1,stated=?3,stated_title=?4,seen_at=?5,gone_at=NULL WHERE id=?1",
            rusqlite::params![crate::id::parse_id_bytes(&source_id)?.as_slice(),crate::id::parse_id_bytes(&target)?.as_slice(),statement.to_string(),stated_title(&statement),ctx.now_ms],
        )?;
        return Ok(());
    }
    let mut writes: Vec<(&str, &Json)> = Vec::new();
    for (name, new) in record
        .fields
        .iter()
        .filter(|(name, _)| map.child(name).is_none() && !map.fixed.contains(&name.as_str()))
    {
        if let Some(value) =
            scalar_update(now.get(name.as_str()), stated.get(name.as_str()), new, same)
        {
            if map.kind == crate::model::Kind::Txn
                && name == "amount_minor"
                && let Some(amount) = value.as_i64()
                && crate::commands::txn::transfer_change(connection, &entity_id, amount, false)?
                    .is_some()
            {
                continue;
            }
            writes.push((name.as_str(), value));
        }
    }
    write_fields(ctx, map, &entity_id, &writes)?;
    let rows_changed = merge_children(ctx, map, &entity_id, Some(&stated), &record.fields)?;
    let mut statement = stated.as_object().cloned().unwrap_or_default();
    let fields = statement_fields(connection, map, &entity_id, Some(&stated), &record.fields)?;
    for (name, value) in &fields {
        // A field written once and never after keeps the source's first words:
        // a statement line's payee is the bank's, whatever a later import (its
        // rules, the member's rename) calls it.
        if map.fixed.contains(&name.as_str()) && statement.contains_key(name) {
            continue;
        }
        statement.insert(name.clone(), value.clone());
    }
    // A record that says what it said, on a link that is not marked gone, changes nothing:
    // one comparison and no write.
    let statement = Json::Object(statement);
    if statement != stated || gone_at.is_some() {
        let source_id_bytes = crate::id::parse_id_bytes(&source_id)?;
        connection.execute(
            "UPDATE source SET stated_shape = 1, stated = ?2, stated_title = ?3, seen_at = ?4, gone_at = NULL
              WHERE id = ?1",
            rusqlite::params![
                source_id_bytes.as_slice(),
                statement.to_string(),
                stated_title(&statement),
                ctx.now_ms
            ],
        )?;
    } else {
        spoke_of(ctx, map, &source_id)?;
    }
    if writes.is_empty() && !rows_changed {
        tally.unchanged += 1;
    } else {
        tally.updated += 1;
        tally.updated_ids.insert(entity_id.clone());
    }
    if restored {
        tally.updated_ids.insert(entity_id);
    }
    Ok(())
}

/// A source the read could judge: what it follows and what it last stated.
struct Followed {
    id: String,
    external_id: String,
    device_id: Option<String>,
    entity_id: Option<String>,
    stated: Json,
}

/// Whether a row is dated before the read began, so the read could not have held
/// it.
fn before_window(
    connection: &Connection,
    map: &SystemMap,
    entity_id: &str,
    since: Option<&str>,
) -> Result<bool> {
    let (Some(column), Some(since)) = (map.window, since) else {
        return Ok(false);
    };
    let host = map.kind.host();
    let entity_id_bytes = crate::id::parse_id_bytes(entity_id)?;
    if is_instant_column(host, column) {
        let dated: Option<i64> = connection
            .query_row(
                &format!(
                    "SELECT {} FROM {} WHERE id = ?1",
                    crate::log::quoted(column),
                    crate::log::quoted(host)
                ),
                [entity_id_bytes.as_slice()],
                |row| row.get(0),
            )
            .optional()?
            .flatten();
        let since_ms = crate::clock::parse_iso_ms(since);
        return Ok(dated
            .zip(since_ms)
            .is_some_and(|(dated, since)| dated < since));
    }
    let dated: Option<String> = connection
        .query_row(
            &format!(
                "SELECT {} FROM {} WHERE id = ?1",
                crate::log::quoted(column),
                crate::log::quoted(host)
            ),
            [entity_id_bytes.as_slice()],
            |row| row.get(0),
        )
        .optional()?
        .flatten();
    Ok(dated.as_deref().is_some_and(|dated| dated < since))
}

/// A complete read that no longer holds a record: take its row away if the
/// member never touched it, and otherwise keep the row and forget the source.
/// The one guard against a read that lost most of what the origin follows lives
/// here ([`DOUBTED_AT_LEAST`]), and a tombstone whose record is gone goes too.
fn settle_absent(
    ctx: &CommandCtx<'_, '_>,
    map: &SystemMap,
    origin: &OriginRow,
    seen: &[(String, Option<String>)],
    since: Option<&str>,
    proven: bool,
    tally: &mut Tally,
) -> Result<()> {
    let connection = ctx.connection();
    let origin_id_bytes = crate::id::parse_id_bytes(&origin.id)?;
    let rows: Vec<Followed> = connection
        .prepare(
            "SELECT id, external_id, device_id, entity_id, stated, stated_shape FROM source
              WHERE origin_id = ?1",
        )?
        .query_map([origin_id_bytes.as_slice()], |row| {
            Ok(Followed {
                id: crate::id::get_id(row, 0)?,
                external_id: row.get(1)?,
                device_id: row.get(2)?,
                entity_id: crate::id::get_opt_id(row, 3)?,
                stated: statement_at(row, 4)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    let seen_keys: std::collections::HashSet<(&str, &str)> = seen
        .iter()
        .map(|(id, device)| (id.as_str(), device.as_deref().unwrap_or("")))
        .collect();
    let absent = |row: &Followed| {
        !seen_keys.contains(&(
            row.external_id.as_str(),
            row.device_id.as_deref().unwrap_or(""),
        ))
    };
    // Another phone's record is not judged lost by this phone's read.
    let other_phone = |row: &Followed| row.device_id.is_some() && row.device_id != origin.device;

    // THE ONE GUARD: how much of what this read could have held did it lose?
    if map.gone == Gone::Trash {
        let (mut followed, mut lost) = (0usize, 0usize);
        for row in &rows {
            let Some(entity_id) = &row.entity_id else {
                continue;
            };
            if other_phone(row)
                || (!(proven && absent(row)) && before_window(connection, map, entity_id, since)?)
                || entity::require(connection, entity_id)?.deleted_at.is_some()
            {
                continue;
            }
            followed += 1;
            lost += usize::from(absent(row));
        }
        if lost >= DOUBTED_AT_LEAST && lost * 2 > followed {
            tally.doubted = lost;
            return Ok(());
        }
    }

    for row in rows.iter().filter(|row| absent(row)) {
        let row_id_bytes = crate::id::parse_id_bytes(&row.id)?;
        let Some(entity_id) = &row.entity_id else {
            // A tombstone whose record is gone is forgotten; the table does not
            // grow with every contact the member ever purged. A record dated
            // before the read began is not one the read could have held.
            let dated = map
                .window
                .and_then(|column| row.stated.get(column))
                .and_then(Json::as_str);
            if since.is_none_or(|since| dated.is_some_and(|dated| dated >= since)) {
                connection.execute(
                    "DELETE FROM source WHERE id = ?1",
                    [row_id_bytes.as_slice()],
                )?;
            }
            continue;
        };
        if !proven && before_window(connection, map, entity_id, since)? {
            continue;
        }
        let held = entity::require(connection, entity_id)?;
        if held.deleted_at.is_some() {
            continue;
        }
        // Another phone's record is forgotten and the row kept, for the new
        // phone to re-find; the owner is nobody's record.
        if other_phone(row) || entity::is_self(connection, entity_id)? {
            connection.execute(
                "DELETE FROM source WHERE id = ?1",
                [row_id_bytes.as_slice()],
            )?;
            tally.forgotten += 1;
            continue;
        }
        // A record several stores state is not gone while another still states it: only this
        // store's link goes, and the row stays followed by the rest (A9).
        let entity_id_bytes = crate::id::parse_id_bytes(entity_id)?;
        let stated_elsewhere: bool = connection.query_row(
            "SELECT EXISTS (SELECT 1 FROM source s JOIN origin o ON o.id = s.origin_id
                             WHERE s.entity_id = ?1 AND s.id <> ?2 AND s.gone_at IS NULL
                               AND o.retired_at IS NULL)",
            [entity_id_bytes.as_slice(), row_id_bytes.as_slice()],
            |found| found.get(0),
        )?;
        if stated_elsewhere {
            connection.execute(
                "DELETE FROM source WHERE id = ?1",
                [row_id_bytes.as_slice()],
            )?;
            tally.forgotten += 1;
            continue;
        }
        if map.gone == Gone::Forget || edited(connection, map, entity_id, &row.stated)? {
            connection.execute(
                "DELETE FROM source WHERE id = ?1",
                [row_id_bytes.as_slice()],
            )?;
            tally.forgotten += 1;
        } else {
            let stamp = trash_stamp(ctx)?;
            let mut trashed = Vec::new();
            entity::trash_one(ctx, entity_id, &stamp, &mut trashed)?;
            connection.execute(
                "UPDATE source SET gone_at = ?2 WHERE id = ?1",
                rusqlite::params![row_id_bytes.as_slice(), stamp.0],
            )?;
            tally.trashed += 1;
        }
    }
    Ok(())
}

/// The records the store says were deleted (`gone`, a delta's word for what a complete read finds
/// absent): each row is kept and its source forgotten, the same end a complete read gives a record
/// of a system that keeps what the phone loses. Only this phone's: another phone's source is its own.
fn forget_gone(
    ctx: &CommandCtx<'_, '_>,
    map: &SystemMap,
    origin: &OriginRow,
    tally: &mut Tally,
    input: &Json,
) -> Result<()> {
    let ids = input.get("gone").and_then(Json::as_array);
    let origin_id_bytes = crate::id::parse_id_bytes(&origin.id)?;
    if map.gone == Gone::Trash {
        let targets: std::collections::BTreeSet<&str> =
            ids.into_iter().flatten().filter_map(Json::as_str).collect();
        if targets.is_empty() {
            return Ok(());
        }
        // `gone` is an explicit subset from a completed metadata walk, not evidence that all
        // records omitted from this content page disappeared. Feed every other source key to the
        // ordinary absence path so its doubt, edits, shared sources, tombstones, and device guards
        // remain identical to a complete enumeration.
        let rows: Vec<(String, Option<String>)> = ctx
            .connection()
            .prepare("SELECT external_id, device_id FROM source WHERE origin_id = ?1")?
            .query_map([origin_id_bytes.as_slice()], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })?
            .collect::<rusqlite::Result<_>>()?;
        let seen: Vec<(String, Option<String>)> = rows
            .into_iter()
            .filter(|(external_id, device_id)| {
                !targets.contains(external_id.as_str())
                    || device_id.as_deref().unwrap_or("") != origin.device.as_deref().unwrap_or("")
            })
            .collect();
        return settle_absent(
            ctx,
            map,
            origin,
            &seen,
            input.get("since").and_then(Json::as_str),
            true,
            tally,
        );
    }
    if map.gone == Gone::Mark {
        for id in ids.into_iter().flatten().filter_map(Json::as_str) {
            tally.forgotten += ctx.connection().execute(
                "UPDATE source SET gone_at = ?4 WHERE origin_id = ?1 AND external_id = ?2
                    AND ifnull(device_id, '') = ?3 AND entity_id IS NOT NULL AND gone_at IS NULL",
                rusqlite::params![
                    origin_id_bytes.as_slice(),
                    id,
                    origin.device.as_deref().unwrap_or_default(),
                    ctx.now_ms
                ],
            )?;
        }
        return Ok(());
    }
    for id in ids.into_iter().flatten().filter_map(Json::as_str) {
        tally.forgotten += ctx.connection().execute(
            "DELETE FROM source WHERE origin_id = ?1 AND external_id = ?2
                AND ifnull(device_id, '') = ?3 AND entity_id IS NOT NULL
                AND EXISTS (SELECT 1 FROM entity e WHERE e.id = source.entity_id AND e.deleted_at IS NULL)",
            rusqlite::params![
                origin_id_bytes.as_slice(),
                id,
                origin.device.as_deref().unwrap_or_default()
            ],
        )?;
    }
    Ok(())
}

/// A followed home the member trashed stays trashed: a pass is not a restore, and a row the
/// store states into it now goes to the trash with it, under the home's own stamp and naming it
/// (`trashed_by`, A13), so one restore of the home brings back exactly what went with it.
fn keep_in_a_trashed_home(ctx: &CommandCtx<'_, '_>, origin: &OriginRow) -> Result<()> {
    let Some(home) = origin.fills.as_deref() else {
        return Ok(());
    };
    let connection = ctx.connection();
    let home_bytes = crate::id::parse_id_bytes(home)?;
    let origin_id_bytes = crate::id::parse_id_bytes(&origin.id)?;
    let stamp: Option<(i64, Option<i64>)> = connection
        .query_row(
            "SELECT deleted_at, purge_at FROM entity WHERE id = ?1 AND deleted_at IS NOT NULL",
            [home_bytes.as_slice()],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let Some((deleted_at, purge_at)) = stamp else {
        return Ok(());
    };
    connection.execute(
        "UPDATE entity SET deleted_at = ?3, purge_at = ?4, trashed_by = ?1
          WHERE deleted_at IS NULL AND parent_id = ?1
            AND id IN (SELECT entity_id FROM source
                        WHERE origin_id = ?2 AND entity_id IS NOT NULL)",
        rusqlite::params![
            home_bytes.as_slice(),
            origin_id_bytes.as_slice(),
            deleted_at,
            purge_at
        ],
    )?;
    Ok(())
}

/// Apply one batch of records from a system.
pub fn apply(ctx: &CommandCtx<'_, '_>, map: &SystemMap) -> Result<serde_json::Value> {
    apply_input(ctx, map, &ctx.input)
}

pub fn apply_input(
    ctx: &CommandCtx<'_, '_>,
    map: &SystemMap,
    input: &Json,
) -> Result<serde_json::Value> {
    apply_input_with_home(ctx, map, input, None)
}

/// Apply one batch while placing newly added records in `new_home`.
///
/// The home is used only for rows this source has never linked before. Existing records keep
/// their member-owned home when the source is read again.
pub fn apply_input_with_home(
    ctx: &CommandCtx<'_, '_>,
    map: &SystemMap,
    input: &Json,
    new_home: Option<&str>,
) -> Result<serde_json::Value> {
    let origin = upsert_origin(ctx, map, input)?;
    // EVERY PASS IS THE STORE'S (B4): the revisions this commit writes say `store` and name the
    // origin, said here, where the origin is known, and never read off the command's name.
    ctx.tx.set_actor(Actor::Store {
        origin_id: origin.id.clone(),
    });
    // THE STORE'S CURSOR RIDES WITH THE RECORDS IT COVERS (#1183): one commit.
    if let Some(cursor) = input
        .get("origin")
        .and_then(|origin| origin.get("cursor"))
        .and_then(Json::as_str)
    {
        origin_cursor::move_to(ctx, &origin.id, cursor)?;
    }
    let on_device = system_row(ctx.connection(), map.system)?.is_some_and(|row| row.on_device);
    let (mut records, refused) = records_of(ctx, map, on_device, input)?;
    if map.system == "contacts" && input["origin"]["ref"] == "android:contacts" {
        keep_android_contact_keys(ctx.connection(), &origin.id, &mut records)?;
    }
    let mut tally = Tally {
        refused: refused.len(),
        ..Tally::default()
    };
    // Bilateral ambiguity check: if two incoming records in the same batch share a matching
    // fingerprint (e.g. two contacts sharing a family number and name), neither auto-merges or
    // tombstone-suppresses.
    let mut fp_counts: std::collections::HashMap<[u8; 32], usize> =
        std::collections::HashMap::new();
    let batch_fps: Vec<Vec<[u8; 32]>> = if let Ok(secret) = vault_match_secret(ctx.connection()) {
        records
            .iter()
            .map(|r| {
                let fps = compute_fingerprints(&secret, map, &r.fields);
                for &fp in &fps {
                    *fp_counts.entry(fp).or_insert(0) += 1;
                }
                fps
            })
            .collect()
    } else {
        vec![Vec::new(); records.len()]
    };
    // A record the system could not read is still there: its row is not absent.
    let mut seen = refused;
    seen.reserve(records.len());
    for (record, fps) in records.iter().zip(batch_fps.iter()) {
        let ambiguous = fps
            .iter()
            .any(|fp| fp_counts.get(fp).copied().unwrap_or(0) > 1);
        claim(ctx, map, record)?;
        merge_record(ctx, map, &origin, record, &mut tally, new_home, ambiguous)?;
        seen.push((record.external_id.clone(), record.device_id.clone()));
    }
    if let Some(added) = map.added {
        added(ctx, &tally.added_ids)?;
    }
    keep_in_a_trashed_home(ctx, &origin)?;
    forget_gone(ctx, map, &origin, &mut tally, input)?;
    let complete = input
        .get("complete")
        .and_then(Json::as_bool)
        .unwrap_or(false);
    // `Gone::Mark` believes only the platform's own deletion signal (`gone`): a camera-roll pass is
    // a cursor walk whose last page is not the library, so its records say nothing of absence.
    if complete && !matches!(map.gone, Gone::Keep | Gone::Mark) {
        settle_absent(
            ctx,
            map,
            &origin,
            &seen,
            input.get("since").and_then(Json::as_str),
            false,
            &mut tally,
        )?;
    }
    let mut output = serde_json::json!({
        "origin": origin.id,
        "added": tally.added,
        "matched": tally.matched,
        "updated": tally.updated,
        "unchanged": tally.unchanged,
        "trashed": tally.trashed,
        "forgotten": tally.forgotten,
        "restored": tally.restored,
        "doubted": tally.doubted,
        "refused": tally.refused,
    });
    if input.get("return_ids").and_then(Json::as_bool) == Some(true) {
        output["added_ids"] = serde_json::json!(tally.added_ids);
        output["updated_ids"] = serde_json::json!(tally.updated_ids);
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Kind;

    #[test]
    fn replacement_matches_seek_their_keys_before_statistics_exist() -> Result<()> {
        let directory = tempfile::tempdir().expect("a directory");
        let vault = crate::Vault::create(directory.path().join("vault.db"))?;
        let check = |sql: &str, key: &str| -> Result<()> {
            let plan = vault.explain_query_plan(sql, &[])?.join("\n");
            assert!(plan.contains(key), "{sql}\n{plan}");
            Ok(())
        };
        check(crate::commands::person::RELATIVE_BY_NAME, "title=?")?;
        check(crate::commands::photo::ALBUM_BY_NAME, "title=?")?;
        check(MATCH_PERSON, "title=?")?;
        check(MATCH_PHOTO, "taken_at=? AND width=? AND height=?")?;
        check(
            MATCH_TOMBSTONE,
            "fingerprint=? AND origin_id=? AND device_id<?",
        )?;
        check(
            MATCH_TOMBSTONE,
            "fingerprint=? AND origin_id=? AND device_id>?",
        )?;
        for map in super::super::SYSTEMS {
            if map.kind == Kind::Person {
                continue;
            }
            let key = match map.match_on {
                [Match::Title] => "title=?",
                [Match::Column("blob")] => "blob=?",
                [Match::Title, Match::Column("starts")] => "starts=?",
                _ => continue,
            };
            check(&live_match_sql(map), key)?;
        }
        Ok(())
    }

    #[test]
    fn tombstones_count_distinct_eligible_sources_and_stop_at_two() -> Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(crate::migrations::BASELINE_SQL)?;
        db.execute_batch(
            "INSERT INTO origin(id,system,ref,label,device_id,created_at)
             VALUES (zeroblob(16),'contacts','fixture','fixture','old',1);
             INSERT INTO source(id,origin_id,system,external_id,device_id,seen_at)
             VALUES (zeroblob(16),zeroblob(16),'contacts','first','old',0),
                    (CAST('0000000000000001' AS BLOB),zeroblob(16),'contacts','second','new',0);
             INSERT INTO source_fingerprint (source_id, fingerprint) SELECT id,zeroblob(32) FROM source;",
        )?;
        let find = |fps: &[[u8; 32]]| unique_tombstone(&db, fps, [0; 16], Some("new"));
        db.execute(
            "INSERT INTO source_fingerprint (source_id, fingerprint)
             SELECT id,?1 FROM source WHERE external_id='first'",
            [[1_u8; 32]],
        )?;
        let one = find(&[[0; 32]])?;
        assert!(one.is_some());
        assert_eq!(find(&[[0; 32], [1; 32]])?, one);
        db.execute(
            "UPDATE source SET device_id='before' WHERE external_id='second'",
            [],
        )?;
        db.execute(
            "INSERT INTO source_fingerprint (source_id, fingerprint)
             SELECT id,?1 FROM source WHERE external_id='second'",
            [[2_u8; 32]],
        )?;
        assert_eq!(find(&[[0; 32]])?, None);
        assert_eq!(find(&[[1; 32], [2; 32]])?, None);
        db.execute(
            "UPDATE source SET device_id='new' WHERE external_id='first'",
            [],
        )?;
        assert_eq!(find(&[[1; 32]])?, None);
        assert_eq!(find(&[[0; 32], [2; 32]])?, find(&[[2; 32]])?);
        assert!(find(&[[0; 32]])?.is_some());
        Ok(())
    }

    #[test]
    fn fingerprints_follow_the_source_through_purge_rebinding_and_deletion() -> Result<()> {
        let db = Connection::open_in_memory()?;
        db.pragma_update(None, "foreign_keys", true)?;
        db.execute_batch(crate::migrations::BASELINE_SQL)?;
        db.execute_batch(
            "INSERT INTO origin(id,system,ref,label,created_at)
             VALUES (zeroblob(16),'contacts','first','fixture',1),
                    (x'01010101010101010101010101010101','contacts','second','fixture',1);
             INSERT INTO entity(id,kind,title,created_at,updated_at)
             VALUES (zeroblob(16),'person','fixture',1,1);
             INSERT INTO source(id,origin_id,system,external_id,device_id,seen_at,
                                entity_id,entity_kind,stated_shape,stated)
             VALUES (zeroblob(16),zeroblob(16),'contacts','fixture','old',0,
                     zeroblob(16),'person',1,'{}');
             INSERT INTO source_fingerprint (source_id, fingerprint)
             VALUES (zeroblob(16),zeroblob(32));",
        )?;
        let find = |origin| unique_tombstone(&db, &[[0; 32]], origin, None);
        assert_eq!(find([0; 16])?, None);
        db.execute(
            "UPDATE source SET entity_id=NULL,entity_kind=NULL,stated_shape=NULL,stated=NULL",
            [],
        )?;
        let one = find([0; 16])?;
        assert!(one.is_some());
        assert!(
            db.execute("UPDATE source_fingerprint SET device_id='wrong'", [])
                .is_err()
        );
        db.execute("UPDATE source SET device_id=NULL", [])?;
        assert_eq!(find([0; 16])?, None);
        db.execute(
            "UPDATE source SET device_id='old',origin_id=?1",
            [[1_u8; 16]],
        )?;
        assert_eq!(find([0; 16])?, None);
        assert_eq!(find([1; 16])?, one);
        db.execute("DELETE FROM source", [])?;
        assert_eq!(find([1; 16])?, None);
        Ok(())
    }

    #[test]
    fn tombstone_work_is_bounded_for_sparse_and_dense_matches() -> Result<()> {
        let measure = |size: i32| -> Result<[i32; 3]> {
            let db = Connection::open_in_memory()?;
            db.execute_batch(crate::migrations::BASELINE_SQL)?;
            db.execute(
                "INSERT INTO origin(id,system,ref,label,device_id,created_at)
                 VALUES (zeroblob(16),'contacts','fixture','fixture','old',1)",
                [],
            )?;
            db.execute(
                "WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM n WHERE x<?1)
                 INSERT INTO source(id,origin_id,system,external_id,device_id,seen_at)
                 SELECT CAST(printf('%016d', x) AS BLOB),zeroblob(16),'contacts',x,'new',0 FROM n",
                [size],
            )?;
            db.execute(
                "INSERT INTO source_fingerprint (source_id, fingerprint)
                 SELECT id,zeroblob(32) FROM source",
                [],
            )?;
            let steps = |count: usize| -> Result<i32> {
                let mut stmt = db.prepare(MATCH_TOMBSTONE)?;
                let mut rows = stmt.query(rusqlite::params![[0_u8; 32], [0_u8; 16], "new"])?;
                for _ in 0..count {
                    assert!(rows.next()?.is_some());
                }
                assert!(rows.next()?.is_none());
                drop(rows);
                Ok(stmt.get_status(rusqlite::StatementStatus::VmStep))
            };
            let none = steps(0)?;
            db.execute(
                "UPDATE source SET device_id='old' WHERE external_id=?1",
                [size],
            )?;
            let sparse = steps(1)?;
            db.execute("UPDATE source SET device_id='old'", [])?;
            Ok([none, sparse, steps(2)?])
        };
        assert_eq!(measure(10)?, measure(1000)?);
        Ok(())
    }
}
