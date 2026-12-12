//! Reading the history: the earlier versions of one entity, and what changed between them.
//!
//! A version is a `revision` row: the entity's state **before** the commit at `at` (by `cause`)
//! changed it. What that commit changed is derived here, at read time, by comparing the version
//! with the one that replaced it (the next row, or the state now for the newest): no diff is
//! stored, so there is no second truth to drift from the states.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde_json::{Map, Value as Json};

use super::Settling;
use super::shape::{BLOB_SLOTS, Part, SHAPE_VERSION, Shape, SlotName, shape};
use crate::canonical::canonical_json;
use crate::error::{Result, VaultError};
use crate::model::Kind;

/// The most versions one page returns.
pub const MAX_PAGE: usize = 100;

/// Who made the change that replaced a version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Who {
    /// The member (a command, an edit, a restore).
    Member,
    /// A phone store the vault follows (`contacts`, `calendar`, `files`, `health`, `statement`):
    /// the change is what the store said, not something the member did.
    Store(String),
    /// The assistant acted on the member's word: the member confirmed it, and the history says
    /// who made it.
    Assistant,
}

impl Who {
    /// Who a revision's `actor` column says made it; a store's `system` is its origin's.
    fn of(actor: &str, system: Option<String>) -> Self {
        match (actor, system) {
            ("store", Some(system)) => Self::Store(system),
            ("assistant", _) => Self::Assistant,
            _ => Self::Member,
        }
    }

    #[must_use]
    pub fn to_json(&self) -> Json {
        match self {
            Self::Member => serde_json::json!({"kind": "member"}),
            Self::Store(system) => serde_json::json!({"kind": "store", "system": system}),
            Self::Assistant => serde_json::json!({"kind": "assistant"}),
        }
    }
}

/// One field that differs between a version and the one that replaced it.
#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    /// `entity.title`, `<kind table>.<column>`, `<child table>[<key>].<column>`, or a whole child
    /// row `<child table>[<key>]` (with `null` on the side that did not have it).
    pub field: String,
    /// The value in this version.
    pub before: Json,
    /// The value in the version that replaced it.
    pub after: Json,
}

/// One earlier version of an entity.
#[derive(Debug, Clone, PartialEq)]
pub struct Version {
    /// The version's number, counting up from one per entity: what a restore names.
    pub seq: i64,
    /// When it was replaced.
    pub at: String,
    /// When it became the record's state: when the version before it was replaced, or, for the
    /// first, when the record was made.
    pub since: String,
    /// Who made it the record's state: who replaced the version before it. The member for the
    /// first, whose making no commit names.
    pub since_by: Who,
    /// Who replaced it.
    pub by: Who,
    /// The command that replaced it, as the commit named it.
    pub cause: String,
    /// What the replacing commit changed, field by field; empty when the two states share no
    /// captured field (an older schema).
    pub changes: Vec<Change>,
}

/// A page of earlier versions, newest first.
#[derive(Debug, Clone, PartialEq)]
pub struct Earlier {
    pub versions: Vec<Version>,
    /// Pass as `before` for the next page; `None` when this is the last.
    pub next: Option<i64>,
}

impl Earlier {
    /// The wire form: `{"versions": [{seq, at, by, cause, changes: [{field, before, after}]}], "next"}`.
    #[must_use]
    pub fn to_json(&self) -> Json {
        serde_json::json!({
            "versions": self.versions.iter().map(|version| serde_json::json!({
                "seq": version.seq,
                "at": version.at,
                "since": version.since,
                "since_by": version.since_by.to_json(),
                "by": version.by.to_json(),
                "cause": version.cause,
                "changes": version.changes.iter().map(|change| serde_json::json!({
                    "field": change.field,
                    "before": change.before,
                    "after": change.after,
                })).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
            "next": self.next,
        })
    }
}

/// A `revision` row, as its cells.
struct Row {
    seq: i64,
    at: String,
    cause: String,
    actor: String,
    /// The `system` of the origin a store's revision names.
    system: Option<String>,
    shape: i64,
    state: String,
    body: Option<String>,
    /// `(slot, blob, media_type)` of every `revision_blob` row of the version.
    blobs: Vec<(String, String, Option<String>)>,
}

const ROW: &str = "seq, at, cause, actor,
    (SELECT o.system FROM origin o WHERE o.id = revision.origin_id), shape, state, body,
    (SELECT json_group_array(json_array(rb.slot, lower(hex(rb.blob)), rb.media_type)) FROM revision_blob rb
      WHERE rb.entity_id = revision.entity_id AND rb.seq = revision.seq)";

fn row_of(row: &rusqlite::Row<'_>) -> rusqlite::Result<Row> {
    let blobs: String = row.get(8)?;
    let blobs: Vec<(String, String, Option<String>)> =
        serde_json::from_str(&blobs).unwrap_or_default();
    Ok(Row {
        seq: row.get(0)?,
        at: crate::clock::format_iso_ms(row.get::<_, i64>(1)?),
        cause: row.get(2)?,
        actor: row.get(3)?,
        system: row.get(4)?,
        shape: row.get(5)?,
        state: row.get(6)?,
        body: row.get(7)?,
        blobs,
    })
}

/// A version's whole state: the stored state with the content cell and every blob put back.
fn assemble(row: &Row) -> Result<Json> {
    if row.shape > SHAPE_VERSION {
        return Err(VaultError::Invariant {
            context: format!(
                "version {} was written in snapshot grammar {}, newer than this build's {SHAPE_VERSION}",
                row.seq, row.shape
            ),
        });
    }
    let mut state: Json = serde_json::from_str(&row.state).map_err(|source| VaultError::Json {
        context: "a version's state".to_owned(),
        source,
    })?;
    if let Some(words) = &row.body
        && let Some(root) = state.as_object_mut()
    {
        root.entry("note".to_owned())
            .or_insert_with(|| Json::Object(Map::new()))
            .as_object_mut()
            .map(|note| note.insert("body".to_owned(), Json::String(words.clone())));
    }
    let named = |name: &str| row.blobs.iter().find(|(slot, _, _)| slot == name);
    let put = |object: &mut Map<String, Json>,
               slot: &super::shape::BlobSlot,
               held: &(String, String, Option<String>)| {
        object.insert(slot.column.to_owned(), Json::String(held.1.clone()));
        if let (Some(column), Some(media_type)) = (slot.media_type, &held.2) {
            object.insert(column.to_owned(), Json::String(media_type.clone()));
        }
    };
    for slot in BLOB_SLOTS {
        match (slot.slot, state.get_mut(slot.table)) {
            (SlotName::One(name), Some(Json::Object(object))) => {
                if let Some(held) = named(name) {
                    put(object, slot, held);
                }
            }
            (SlotName::PerRow(prefix), Some(Json::Array(rows))) => {
                for object in rows.iter_mut().filter_map(Json::as_object_mut) {
                    let Some(row_id) = object.get("id").and_then(Json::as_str).map(str::to_owned)
                    else {
                        continue;
                    };
                    if let Some(held) = named(&format!("{prefix}:{row_id}")) {
                        put(object, slot, held);
                    }
                }
            }
            _ => {}
        }
    }
    Ok(state)
}

/// Open a read-only connection to the same database file, seeing the last committed WAL state
/// (i.e. the exact pre-commit snapshot while `connection` holds an uncommitted write transaction).
/// Returns `Ok(None)` for in-memory databases that have no file path.
pub(crate) fn open_snapshot(connection: &Connection) -> Result<Option<Connection>> {
    let Some(path) = connection.path() else {
        return Ok(None);
    };
    if path.is_empty() {
        return Ok(None);
    }
    let snapshot = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    crate::file::apply_snapshot_key_for_path(&snapshot, path)?;
    snapshot.pragma_update(None, "query_only", "ON")?;
    snapshot.pragma_update(None, "wal_autocheckpoint", 0)?;
    snapshot.busy_timeout(std::time::Duration::from_secs(5))?;
    Ok(Some(snapshot))
}

fn value_ref_to_json(value: ValueRef<'_>) -> rusqlite::Result<Json> {
    Ok(match value {
        ValueRef::Null => Json::Null,
        ValueRef::Integer(i) => Json::Number(i.into()),
        ValueRef::Real(f) => serde_json::Number::from_f64(f).map_or(Json::Null, Json::Number),
        ValueRef::Text(bytes) => Json::String(String::from_utf8_lossy(bytes).into_owned()),
        ValueRef::Blob(bytes) if bytes.len() == 16 => {
            let formatted = crate::id::format_id_bytes(bytes).map_err(|err| {
                rusqlite::Error::FromSqlConversionFailure(
                    0,
                    rusqlite::types::Type::Blob,
                    Box::new(err),
                )
            })?;
            Json::String(formatted)
        }
        ValueRef::Blob(bytes) => Json::String(crate::blob::encode_hash(bytes)),
    })
}

fn read_part_row(row: &rusqlite::Row<'_>, columns: &[String]) -> rusqlite::Result<Json> {
    let mut map = Map::with_capacity(columns.len());
    for (index, column) in columns.iter().enumerate() {
        map.insert(column.clone(), value_ref_to_json(row.get_ref(index)?)?);
    }
    Ok(Json::Object(map))
}

/// The state of an entity now, as the history keeps states: `None` when there is no such entity.
///
/// # Errors
/// A database error.
pub fn current_state(connection: &Connection, id: &str) -> Result<Option<Json>> {
    let id_bytes = crate::id::parse_id_bytes(id)?;
    let entity: Option<(String, String, Option<String>)> = connection
        .prepare_cached("SELECT kind, title, parent_id FROM entity WHERE id = ?1")?
        .query_row([id_bytes], |row| {
            Ok((row.get(0)?, row.get(1)?, crate::id::get_opt_id(row, 2)?))
        })
        .optional()?;
    let Some((kind_str, title, parent_id)) = entity else {
        return Ok(None);
    };
    let Some(kind) = Kind::parse(&kind_str) else {
        return Ok(None);
    };
    let shape = shape(connection)?;
    let Some(host) = shape.part(kind.host()) else {
        return Ok(None);
    };
    let mut root = Map::new();
    let mut entity_map = Map::with_capacity(2);
    entity_map.insert("title".to_owned(), Json::String(title));
    entity_map.insert(
        "parent_id".to_owned(),
        parent_id.map_or(Json::Null, Json::String),
    );
    root.insert("entity".to_owned(), Json::Object(entity_map));
    let host_row: Option<Json> = connection
        .prepare_cached(&host.select_sql)?
        .query_row([id_bytes], |row| read_part_row(row, &host.columns))
        .optional()?;
    root.insert(host.name.to_owned(), host_row.unwrap_or(Json::Null));
    for child in shape.children_of(host.name) {
        if child.name == "task_section" && kind != crate::model::Kind::TaskList {
            continue;
        }
        let mut statement = connection.prepare_cached(&child.select_sql)?;
        let value = if child.is_one() {
            statement
                .query_row([id_bytes], |row| read_part_row(row, &child.columns))
                .optional()?
                .unwrap_or(Json::Null)
        } else {
            let rows = statement
                .query_map([id_bytes], |row| read_part_row(row, &child.columns))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Json::Array(rows)
        };
        root.insert(child.name.to_owned(), value);
    }
    Ok(Some(Json::Object(root)))
}

/// The state version `seq` of an entity holds, whole: `None` when the entity has no such version.
///
/// # Errors
/// A database error.
pub fn version_state(connection: &Connection, id: &str, seq: i64) -> Result<Option<Json>> {
    let id_bytes = crate::id::parse_id_bytes(id)?;
    let row = connection
        .query_row(
            &format!("SELECT {ROW} FROM revision WHERE entity_id = ?1 AND seq = ?2"),
            rusqlite::params![id_bytes, seq],
            row_of,
        )
        .optional()?;
    let Some(mut state) = row.as_ref().map(assemble).transpose()? else {
        return Ok(None);
    };
    fill_body(connection, id, seq, &mut state)?;
    Ok(Some(state))
}

/// A note version that kept no words (its commit left them as they were) held the words the next
/// newer version that kept some holds, else the note's own: put them back, so one state is one
/// state whether or not the words were copied.
fn fill_body(connection: &Connection, id: &str, seq: i64, state: &mut Json) -> Result<()> {
    let elided = state
        .get("note")
        .and_then(Json::as_object)
        .is_some_and(|note| !note.contains_key("body"));
    if !elided {
        return Ok(());
    }
    let id_bytes = crate::id::parse_id_bytes(id)?;
    let newer: Option<String> = connection
        .query_row(
            "SELECT body FROM revision WHERE entity_id = ?1 AND seq > ?2 AND body IS NOT NULL
              ORDER BY seq LIMIT 1",
            rusqlite::params![id_bytes, seq],
            |row| row.get(0),
        )
        .optional()?;
    let words = match newer {
        Some(words) => Some(Json::String(words)),
        None => current_state(connection, id)?.and_then(|now| now.pointer("/note/body").cloned()),
    };
    if let (Some(words), Some(note)) = (words, state.get_mut("note").and_then(Json::as_object_mut))
    {
        note.insert("body".to_owned(), words);
    }
    Ok(())
}

/// The entity's monotonic concurrency version (`entity.edit_version`), bumped on every
/// committed mutation including folded quiet autosaves, child edits, and undo.
///
/// # Errors
/// A database error.
pub fn edit_version(connection: &Connection, id: &str) -> Result<i64> {
    let id_bytes = crate::id::parse_id_bytes(id)?;
    Ok(connection
        .query_row(
            "SELECT edit_version FROM entity WHERE id = ?1",
            [id_bytes],
            |row| row.get(0),
        )
        .unwrap_or(0))
}

/// What [`edit_version`] will be once the commit in progress settles: `edit_version + 1`
/// whenever the entity already existed before this commit and its state changed (even if
/// visible history folds the save into an open quiet session), else `edit_version`.
///
/// # Errors
/// A database error.
pub fn edit_version_after(connection: &Connection, id: &str) -> Result<i64> {
    let now = edit_version(connection, id)?;
    if connection.is_autocommit() {
        return Ok(now);
    }
    let Some(snapshot) = open_snapshot(connection)? else {
        return Ok(now);
    };
    let (Some(before), Some(after)) = (
        current_state(&snapshot, id)?,
        current_state(connection, id)?,
    ) else {
        return Ok(now);
    };
    if canonical_json(&before)? == canonical_json(&after)? {
        return Ok(now);
    }
    Ok(now + 1)
}

/// The entity's revision: the newest version the history holds, 0 when it keeps none (a record
/// no edit has changed). The number a save names to say which state it was made from. It reads
/// the primary key's last entry for the entity, never the table.
///
/// # Errors
/// A database error.
pub fn head(connection: &Connection, id: &str) -> Result<i64> {
    let id_bytes = crate::id::parse_id_bytes(id)?;
    Ok(connection.query_row(
        "SELECT COALESCE(MAX(seq), 0) FROM revision WHERE entity_id = ?1",
        [id_bytes],
        |row| row.get(0),
    )?)
}

/// What [`head`] will be once the commit in progress settles: the head, plus one when the
/// commit has changed what a member can see of the entity (the same test [`super::settle`] makes
/// at the door) and keeps a version for it. A QUIET save that folds into the session of the
/// newest version keeps none, so the head does not move: the same decision `settle` makes
/// ([`super::folds`]) is made here with the same facts (`now`, the commit's [`Settling`]). A handler
/// answers it as the new revision, and the next save names it.
///
/// # Errors
/// A database error.
pub fn head_after(
    connection: &Connection,
    id: &str,
    now: &str,
    settling: &Settling,
) -> Result<i64> {
    let head_now = head(connection, id)?;
    if connection.is_autocommit() {
        return Ok(head_now);
    }
    let Some(snapshot) = open_snapshot(connection)? else {
        return Ok(head_now);
    };
    let (Some(before), Some(after)) = (
        current_state(&snapshot, id)?,
        current_state(connection, id)?,
    ) else {
        return Ok(head_now);
    };
    if canonical_json(&before)? == canonical_json(&after)? {
        return Ok(head_now);
    }
    if settling.quiet && super::folds(connection, id, &before, &after, now, settling)? {
        return Ok(head_now);
    }
    Ok(edit_version(connection, id)? + 1)
}

/// How many earlier versions an entity holds: what a detail screen's "Earlier versions" entry
/// counts. It reads the entity's own rows (the key prefix), never the vault's.
///
/// # Errors
/// A database error.
pub fn count(connection: &Connection, id: &str) -> Result<u32> {
    let id_bytes = crate::id::parse_id_bytes(id)?;
    let held: i64 = connection.query_row(
        "SELECT COUNT(*) FROM revision WHERE entity_id = ?1",
        [id_bytes],
        |row| row.get(0),
    )?;
    Ok(u32::try_from(held).unwrap_or(u32::MAX))
}

/// What a detail screen's "Earlier versions" entry counts: [`count`], except that an item in the
/// trash offers none (its versions come back with it). The one place that rule is decided.
///
/// # Errors
/// A database error.
pub fn offered(connection: &Connection, id: &str) -> Result<u32> {
    let id_bytes = crate::id::parse_id_bytes(id)?;
    let trashed: bool = connection.query_row(
        "SELECT EXISTS (SELECT 1 FROM entity WHERE id = ?1 AND deleted_at IS NOT NULL)",
        [id_bytes],
        |row| row.get(0),
    )?;
    if trashed {
        Ok(0)
    } else {
        count(connection, id)
    }
}

/// The earlier versions of one entity, newest first, a page at a time (`before` is the `next` of
/// the page before; `limit` is at most [`MAX_PAGE`]). Each carries what changed when it was
/// replaced.
///
/// # Errors
/// A database error.
pub fn earlier_versions(
    connection: &Connection,
    id: &str,
    before: Option<i64>,
    limit: usize,
) -> Result<Earlier> {
    let id_bytes = crate::id::parse_id_bytes(id)?;
    let limit = limit.clamp(1, MAX_PAGE);
    let shape = shape(connection)?;
    let rows: Vec<Row> = {
        let mut statement = connection.prepare_cached(&format!(
            "SELECT {ROW} FROM revision WHERE entity_id = ?1 AND seq < ?2
              ORDER BY seq DESC LIMIT ?3"
        ))?;
        statement
            .query_map(
                rusqlite::params![
                    id_bytes,
                    before.unwrap_or(i64::MAX),
                    i64::try_from(limit + 1).unwrap_or(i64::MAX)
                ],
                row_of,
            )?
            .collect::<rusqlite::Result<_>>()?
    };
    let more = rows.len() > limit;
    let shown = &rows[..rows.len().min(limit)];
    let Some(newest) = shown.first() else {
        return Ok(Earlier {
            versions: Vec::new(),
            next: None,
        });
    };
    // What replaced the newest version shown: the next row up, or the entity as it is.
    let mut replacement = match next_seq(connection, id, newest.seq)? {
        Some(next) => version_state(connection, id, next)?,
        None => current_state(connection, id)?,
    };
    // The version below the last one shown dates it: the extra row read, else the record's birth.
    let birth: (String, Who) = match rows.get(shown.len()) {
        Some(below) => (
            below.at.clone(),
            Who::of(&below.actor, below.system.clone()),
        ),
        None => (
            connection
                .query_row(
                    "SELECT created_at FROM entity WHERE id = ?1",
                    [id_bytes],
                    |row| Ok(crate::clock::format_iso_ms(row.get::<_, i64>(0)?)),
                )
                .optional()?
                .unwrap_or_default(),
            Who::Member,
        ),
    };
    let mut versions = Vec::with_capacity(shown.len());
    for (index, row) in shown.iter().enumerate() {
        let mut state = assemble(row)?;
        fill_body(connection, id, row.seq, &mut state)?;
        let mut changes = replacement
            .as_ref()
            .map_or_else(Vec::new, |after| diff(shape, &state, after));
        // The diff is read on the ciphertexts (two seals of one value differ, which is how a
        // changed secret is seen); what leaves this function never carries one.
        changes.iter_mut().for_each(|change| mask(shape, change));
        versions.push(Version {
            seq: row.seq,
            at: row.at.clone(),
            since: shown
                .get(index + 1)
                .map_or_else(|| birth.0.clone(), |below| below.at.clone()),
            since_by: shown.get(index + 1).map_or_else(
                || birth.1.clone(),
                |below| Who::of(&below.actor, below.system.clone()),
            ),
            by: Who::of(&row.actor, row.system.clone()),
            cause: row.cause.clone(),
            changes,
        });
        replacement = Some(state);
    }
    Ok(Earlier {
        next: more.then(|| shown.last().map(|row| row.seq)).flatten(),
        versions,
    })
}

/// The smallest existing `seq` strictly greater than `seq`, if any.
fn next_seq(connection: &Connection, id: &str, seq: i64) -> Result<Option<i64>> {
    let id_bytes = crate::id::parse_id_bytes(id)?;
    Ok(connection
        .prepare_cached(
            "SELECT seq FROM revision WHERE entity_id = ?1 AND seq > ?2 ORDER BY seq ASC LIMIT 1",
        )?
        .query_row(rusqlite::params![id_bytes, seq], |row| row.get(0))
        .optional()?)
}

/// The state a version was replaced by: the next version up, else the record as it is.
fn replacement_of(connection: &Connection, id: &str, seq: i64) -> Result<Option<Json>> {
    match next_seq(connection, id, seq)? {
        Some(next) => version_state(connection, id, next),
        None => current_state(connection, id),
    }
}

/// What version `seq` changed, as the values themselves (a sealed cell is its ciphertext, never
/// masked), in the form [`earlier_versions`] reads it. `None` when there is no such version.
///
/// # Errors
/// A database error.
pub fn changes_by(connection: &Connection, id: &str, seq: i64) -> Result<Option<Vec<Change>>> {
    let Some(state) = version_state(connection, id, seq)? else {
        return Ok(None);
    };
    let shape = shape(connection)?;
    Ok(replacement_of(connection, id, seq)?.map(|after| diff(shape, &state, &after)))
}

/// Whether two field names are one field or one holds the other (`contact_point[a]` and
/// `contact_point[a].value`).
fn touches(left: &str, right: &str) -> bool {
    let inside = |outer: &str, inner: &str| {
        inner.len() > outer.len()
            && inner.starts_with(outer)
            && inner[outer.len()..].starts_with('.')
    };
    left == right || inside(left, right) || inside(right, left)
}

/// Whether any version newer than `seq` changed a field that version `seq` changed. A newer
/// change to something else (a star, a tag, another field) does not stand in the way of taking
/// `seq` back; one to the same field does, because taking `seq` back would lose it.
///
/// # Errors
/// A database error.
pub fn changed_since(connection: &Connection, id: &str, seq: i64) -> Result<bool> {
    let Some(mine) = changes_by(connection, id, seq)? else {
        return Ok(false);
    };
    let id_bytes = crate::id::parse_id_bytes(id)?;
    let later_seqs: Vec<i64> = connection
        .prepare_cached(
            "SELECT seq FROM revision WHERE entity_id = ?1 AND seq > ?2 ORDER BY seq ASC",
        )?
        .query_map(rusqlite::params![id_bytes, seq], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for later in later_seqs {
        let Some(theirs) = changes_by(connection, id, later)? else {
            continue;
        };
        if theirs
            .iter()
            .any(|a| mine.iter().any(|b| touches(&a.field, &b.field)))
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// What a sealed cell reads as in a [`Change`]: the vault's own placeholder, so a change to a
/// secret is shown as a change and its value (or its ciphertext) is shown to no one. A cell that
/// held nothing stays `null`, which is how a reader tells "set" from "changed".
pub const MASK: &str = crate::commands::locker::SEALED_PLACEHOLDER;

fn masked_cell(value: &Json) -> Json {
    if value.is_null() {
        Json::Null
    } else {
        Json::String(MASK.to_owned())
    }
}

/// Mask the sealed cells of one side of a change: the whole value of a sealed column, or the
/// sealed columns inside a whole row.
fn mask_side(shape: &Shape, table: &str, column: Option<&str>, value: &mut Json) {
    let Some(part) = shape.part(table) else {
        return;
    };
    match (column, value) {
        (Some(column), value) if super::shape::is_sealed(part.name, column) => {
            *value = masked_cell(value);
        }
        (None, Json::Object(row)) => {
            for (column, cell) in row.iter_mut() {
                if super::shape::is_sealed(part.name, column) {
                    *cell = masked_cell(cell);
                }
            }
        }
        _ => {}
    }
}

fn mask(shape: &Shape, change: &mut Change) {
    // `locker_item.password`, `locker_item_field[<id>].value_sealed`, `locker_item_field[<id>]`.
    let (head, column) = match change.field.split_once("].") {
        Some((head, column)) => (head, Some(column)),
        None => match change.field.split_once('.') {
            Some((head, column)) => (head, Some(column)),
            None => (change.field.trim_end_matches(']'), None),
        },
    };
    let table = head.split('[').next().unwrap_or(head);
    mask_side(shape, table, column, &mut change.before);
    mask_side(shape, table, column, &mut change.after);
}

/// One earlier version of an entity, whole: every field it held, and what changed it.
#[derive(Debug, Clone, PartialEq)]
pub struct Record {
    /// The version as the list reads it: its number, instants, who made and replaced it, and what
    /// the replacing commit changed.
    pub version: Version,
    /// Every captured field the version held, named as [`Change::field`] names them: the entity's
    /// and its kind row's columns one by one (`entity.title`, `person.role`), and each row of a
    /// child table whole (`contact_point[<key>]`, the row as a JSON object). A sealed cell reads
    /// as [`MASK`], as in the list.
    pub fields: Vec<(String, Json)>,
}

/// The record as version `seq` held it: `None` when the entity has no such version. Sealed cells
/// are kept as ciphertext and masked on this read; see [`super::OMITTED`].
///
/// # Errors
/// A database error.
pub fn record(connection: &Connection, id: &str, seq: i64) -> Result<Option<Record>> {
    let Some(state) = version_state(connection, id, seq)? else {
        return Ok(None);
    };
    // The list's own read of this one version: its instants, its authors and its changes.
    let page = earlier_versions(connection, id, seq.checked_add(1), 1)?;
    let Some(version) = page.versions.into_iter().find(|version| version.seq == seq) else {
        return Ok(None);
    };
    let shape = shape(connection)?;
    // Like the list, what leaves here never carries a sealed cell's ciphertext.
    let fields = fields_of(shape, &state)
        .into_iter()
        .map(|(field, value)| {
            let mut cell = Change {
                field,
                before: value,
                after: Json::Null,
            };
            mask(shape, &mut cell);
            (cell.field, cell.before)
        })
        .collect();
    Ok(Some(Record { version, fields }))
}

/// Every field a state holds, in a stable order (see [`Record::fields`]).
fn fields_of(shape: &Shape, state: &Json) -> Vec<(String, Json)> {
    let mut fields = Vec::new();
    let Some(state) = state.as_object() else {
        return fields;
    };
    let ordered: BTreeMap<&String, &Json> = state.iter().collect();
    for (table, value) in ordered {
        if table == "entity" {
            for (column, cell) in value.as_object().into_iter().flatten() {
                fields.push((format!("entity.{column}"), cell.clone()));
            }
            continue;
        }
        let Some(part) = shape.part(table) else {
            continue;
        };
        if part.is_one() {
            for (column, cell) in value.as_object().into_iter().flatten() {
                if part.columns.contains(column) {
                    fields.push((format!("{}.{column}", part.name), cell.clone()));
                }
            }
        } else {
            for row in value.as_array().into_iter().flatten() {
                fields.push((format!("{}[{}]", part.name, key_of(part, row)), row.clone()));
            }
        }
    }
    fields
}

fn same(left: &Json, right: &Json) -> bool {
    match (canonical_json(left), canonical_json(right)) {
        (Ok(left), Ok(right)) => left == right,
        _ => left == right,
    }
}

/// The fields two states differ in, in a stable order. A table or column only one of them
/// captured is not compared: it was not known then, which is not a change.
fn diff(shape: &Shape, before: &Json, after: &Json) -> Vec<Change> {
    let mut changes = Vec::new();
    let (Some(before), Some(after)) = (before.as_object(), after.as_object()) else {
        return changes;
    };
    let tables: BTreeSet<&String> = before
        .keys()
        .filter(|key| after.contains_key(*key))
        .collect();
    for table in tables {
        let (left, right) = (&before[table], &after[table]);
        if table == "entity" {
            columns(&mut changes, "entity", left, right, None);
            continue;
        }
        let Some(part) = shape.part(table) else {
            continue;
        };
        if part.is_one() {
            one(&mut changes, part, left, right);
        } else {
            many(&mut changes, part, left, right);
        }
    }
    changes
}

fn columns(
    changes: &mut Vec<Change>,
    prefix: &str,
    left: &Json,
    right: &Json,
    only: Option<&Part>,
) {
    let (Some(left), Some(right)) = (left.as_object(), right.as_object()) else {
        return;
    };
    for (column, was) in left {
        let Some(is) = right.get(column) else {
            continue;
        };
        if only.is_some_and(|part| !part.columns.contains(column)) || same(was, is) {
            continue;
        }
        changes.push(Change {
            field: format!("{prefix}.{column}"),
            before: was.clone(),
            after: is.clone(),
        });
    }
}

fn one(changes: &mut Vec<Change>, part: &Part, left: &Json, right: &Json) {
    match (left.is_null(), right.is_null()) {
        (true, true) => {}
        (false, false) => columns(changes, part.name, left, right, Some(part)),
        _ => changes.push(Change {
            field: part.name.to_owned(),
            before: left.clone(),
            after: right.clone(),
        }),
    }
}

/// The key a row of a child table goes by: its key columns' values, joined.
pub(super) fn key_of(part: &Part, row: &Json) -> String {
    part.key
        .iter()
        .map(|column| match row.get(column) {
            Some(Json::String(text)) => text.clone(),
            Some(other) => other.to_string(),
            None => String::new(),
        })
        .collect::<Vec<_>>()
        .join("/")
}

fn many(changes: &mut Vec<Change>, part: &Part, left: &Json, right: &Json) {
    let index = |rows: &Json| -> BTreeMap<String, Json> {
        rows.as_array()
            .into_iter()
            .flatten()
            .map(|row| (key_of(part, row), row.clone()))
            .collect()
    };
    let (was, is) = (index(left), index(right));
    let keys: BTreeSet<&String> = was.keys().chain(is.keys()).collect();
    for key in keys {
        match (was.get(key), is.get(key)) {
            (Some(left), Some(right)) => {
                columns(
                    changes,
                    &format!("{}[{key}]", part.name),
                    left,
                    right,
                    Some(part),
                );
            }
            (left, right) => changes.push(Change {
                field: format!("{}[{key}]", part.name),
                before: left.cloned().unwrap_or(Json::Null),
                after: right.cloned().unwrap_or(Json::Null),
            }),
        }
    }
}

/// The titles of the records a version names by id (a list, an album, an item a record was linked
/// to), in the order of `ids`. One the vault no longer holds is left out, and so is a Locker
/// item: a title from behind Locker's wall is never carried by another record's history.
///
/// # Errors
/// A database error.
pub fn titles(connection: &Connection, ids: &[String]) -> Result<Vec<(String, String)>> {
    let mut statement = connection
        .prepare_cached("SELECT title FROM entity WHERE id = ?1 AND kind <> 'locker_item'")?;
    let mut found = Vec::new();
    for id in ids {
        let id_bytes = crate::id::parse_id_bytes(id)?;
        if let Some(title) = statement
            .query_row([id_bytes], |row| row.get::<_, String>(0))
            .optional()?
        {
            found.push((id.clone(), title));
        }
    }
    Ok(found)
}
