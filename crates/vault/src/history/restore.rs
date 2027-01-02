//! Putting an earlier version back.
//!
//! A restore is an ordinary write: it sets the entity's title, kind row and child rows to what
//! the version holds, through the same tables an edit writes (so every CHECK, foreign key and
//! trigger holds, and a refusal is the table's own sentence), stamps the entity (so the search
//! index follows) and runs what an ordinary edit of the kind derives afterwards (a note's links).
//! The commit then keeps the state it replaced as a new version, so a restore is undone by
//! restoring again.
//!
//! Only columns that differ are written, so a restore to what is already held writes nothing,
//! and a `BEFORE UPDATE OF` rule on a column the version does not change is not woken.
//!
//! A column that points at something that is gone (a place that was purged, bytes that were
//! collected) is left as it is and named in [`Restored::kept_current`]: the rest of the version
//! comes back, and nothing is made to point at nothing. The record's HOME (`entity.parent_id`) comes
//! back the same way: it goes back through [`crate::commands::entity::move_home`], and when the
//! home it had is no longer a live holder that may hold the record (it was trashed or purged, or
//! the record's own descendants now hold it) the record stays where it is now and
//! `entity.parent_id` is named in `kept_current`.

use rusqlite::types::Value as Sql;
use serde_json::Value as Json;

use super::read::{current_state, key_of, version_state};
use super::shape::{BLOB_SLOTS, CONTENT, Part, shape};
use crate::canonical::canonical_json;
use crate::commands::CommandCtx;
use crate::error::Result;

/// What a restore did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Restored {
    /// Whether anything was written: a version equal to what is held restores nothing.
    pub restored: bool,
    /// The fields left as they were because what they point at is gone.
    pub kept_current: Vec<String>,
}

/// How much of a version a restore puts back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// Everything the version captured.
    All,
    /// Only what a version's page shows: the title, a note's words, the bytes a blob slot names.
    Content,
}

/// Put version `seq` of entity `id` back. `None` when the entity has no such version.
///
/// # Errors
/// A database error, including a table's own refusal of the state.
pub fn restore_version(
    ctx: &CommandCtx<'_, '_>,
    id: &str,
    seq: i64,
    scope: Scope,
) -> Result<Option<Restored>> {
    let connection = ctx.connection();
    let Some(wanted) = version_state(connection, id, seq)? else {
        return Ok(None);
    };
    let Some(now) = current_state(connection, id)? else {
        return Ok(None);
    };
    restore_state(ctx, id, &wanted, &now, scope).map(Some)
}

/// Take back only what version `seq` changed (`history.undo` naming a version that is not the
/// newest): the record as it is now, with each field the version changed put back to the value it
/// held. What was changed since in other fields stays. `None` when the record or the version is
/// not there.
///
/// # Errors
/// A database error, including a table's own refusal of the state.
pub fn restore_changes(ctx: &CommandCtx<'_, '_>, id: &str, seq: i64) -> Result<Option<Restored>> {
    let connection = ctx.connection();
    let Some(changes) = super::read::changes_by(connection, id, seq)? else {
        return Ok(None);
    };
    let Some(now) = current_state(connection, id)? else {
        return Ok(None);
    };
    let shape = shape(connection)?;
    let mut wanted = now.clone();
    for change in &changes {
        put_back(shape, &mut wanted, change);
    }
    restore_state(ctx, id, &wanted, &now, Scope::All).map(Some)
}

/// Put one change's earlier value over `state`: a column, or a whole child row (`null` removes it).
fn put_back(shape: &super::shape::Shape, state: &mut Json, change: &super::read::Change) {
    let field = change.field.as_str();
    // `alias[key]` or `alias[key].column`: a row of a child table.
    if let Some((alias, rest)) = field.split_once('[')
        && let Some((key, column)) = rest.rsplit_once(']')
        && let Some(part) = shape.part(alias)
    {
        let Some(rows) = state.get_mut(alias).and_then(Json::as_array_mut) else {
            return;
        };
        let at = rows.iter().position(|row| key_of(part, row) == key);
        match (column.strip_prefix('.'), at) {
            (Some(column), Some(at)) => {
                if let Some(row) = rows[at].as_object_mut() {
                    row.insert(column.to_owned(), change.before.clone());
                }
            }
            (None, Some(at)) if change.before.is_null() => {
                rows.remove(at);
            }
            (None, Some(at)) => rows[at] = change.before.clone(),
            (None, None) if !change.before.is_null() => rows.push(change.before.clone()),
            _ => {}
        }
        return;
    }
    // `table.column`: a column of the entity or of a kind's row (or a one-to-one child's).
    if let Some((table, column)) = field.split_once('.')
        && let Some(row) = state.get_mut(table).and_then(Json::as_object_mut)
    {
        row.insert(column.to_owned(), change.before.clone());
        return;
    }
    // A whole one-to-one child: present or not.
    if let Some(object) = state.as_object_mut() {
        object.insert(field.to_owned(), change.before.clone());
    }
}

pub(crate) fn other_currency<'a>(wanted: &'a Json, now: &Json) -> Option<&'a str> {
    let was = wanted.pointer("/account/currency")?.as_str()?;
    let is = now.pointer("/account/currency")?.as_str()?;
    (was != is).then_some(was)
}

/// Write `wanted` over `now` for entity `id` (see [`restore_version`]).
fn restore_state(
    ctx: &CommandCtx<'_, '_>,
    id: &str,
    wanted: &Json,
    now: &Json,
    scope: Scope,
) -> Result<Restored> {
    // A version put back is a version of its own, even when the caller marked the commit quiet.
    ctx.end_quiet();
    let connection = ctx.connection();
    let shape = shape(connection)?;
    let mut writer = Writer {
        ctx,
        id,
        changed: false,
        kept: Vec::new(),
    };
    if let (Some(was), Some(is)) = (
        wanted.pointer("/entity/title").and_then(Json::as_str),
        now.pointer("/entity/title").and_then(Json::as_str),
    ) && was != is
    {
        // The one rename path: what waits for the old title is resolved like any rename.
        crate::commands::entity::rename(ctx, id, was)?;
        writer.changed = true;
    }
    if scope == Scope::All
        && let Some(was) = other_currency(wanted, now)
    {
        crate::commands::money::relabel(connection, id, was)?;
        writer.changed = true;
    }
    // A version from before the home was kept names none: it says nothing about it.
    if scope == Scope::All
        && let (Some(was), Some(is)) = (
            wanted.pointer("/entity/parent_id"),
            now.pointer("/entity/parent_id"),
        )
        && was != is
    {
        writer.home(was.as_str())?;
    }
    let occurrence_reset = scope == Scope::All
        && now.get("event").is_some_and(Json::is_object)
        && (now.pointer("/event/rule") != wanted.pointer("/event/rule")
            || now.pointer("/event/timing") != wanted.pointer("/event/timing"));
    if occurrence_reset {
        // Clear occurrences before updating `event.rule`/`event.timing` so
        // `event_with_occurrences_keeps_rule_and_timing` does not block restoring the host row.
        ctx.connection().execute(
            "DELETE FROM occurrence WHERE series_id = ?1",
            [crate::id::parse_id_bytes(id)?],
        )?;
        writer.changed = true;
    }
    for part in shape.hosts() {
        let (Some(wanted_row), Some(held_row)) = (
            wanted.get(part.name).filter(|row| row.is_object()),
            now.get(part.name).filter(|row| row.is_object()),
        ) else {
            continue;
        };
        let only: Option<Vec<&str>> = (scope == Scope::Content).then(|| {
            let mut columns: Vec<&str> = CONTENT
                .iter()
                .filter(|(table, _)| *table == part.name)
                .map(|(_, column)| *column)
                .collect();
            for slot in BLOB_SLOTS.iter().filter(|slot| slot.table == part.name) {
                columns.push(slot.column);
                columns.extend(slot.media_type);
            }
            columns
        });
        writer.update(part, wanted_row, held_row, &[], only.as_deref())?;
    }
    if scope == Scope::All {
        let empty = Json::Array(Vec::new());
        for host in shape.hosts() {
            if now.get(host.name).is_none_or(Json::is_null) {
                continue;
            }
            for child in shape.children_of(host.name) {
                let (Some(wanted_rows), Some(held_rows)) =
                    (wanted.get(child.name), now.get(child.name))
                else {
                    continue;
                };
                let effective_held = if occurrence_reset && child.name == "occurrence" {
                    &empty
                } else {
                    held_rows
                };
                writer.child(child, wanted_rows, effective_held)?;
            }
        }
    }
    if writer.changed {
        if let (Some(body), Some(was)) = (
            wanted.pointer("/note/body").and_then(Json::as_str),
            now.pointer("/note/body").and_then(Json::as_str),
        ) && body != was
        {
            let starter = connection.query_row(
                "SELECT teaching_starter FROM note WHERE id = ?1",
                [crate::id::parse_id_bytes(id)?],
                |row| row.get::<_, i64>(0),
            )?;
            crate::commands::note::sync_tags(ctx, id, body)?;
            connection.execute(
                "UPDATE note SET teaching_starter = ?2 WHERE id = ?1",
                rusqlite::params![crate::id::parse_id_bytes(id)?, starter],
            )?;
        }
        ctx.touch(id)?;
    }
    Ok(Restored {
        restored: writer.changed,
        kept_current: writer.kept,
    })
}

struct Writer<'a, 'tx, 'conn> {
    ctx: &'a CommandCtx<'tx, 'conn>,
    id: &'a str,
    changed: bool,
    kept: Vec<String>,
}

fn sql_of_column(part: &Part, column: &str, value: &Json) -> Sql {
    let is_blob = part
        .references
        .get(column)
        .is_some_and(|(table, to)| table == "blob" && to == "hash");
    if is_blob
        && let Json::String(text) = value
        && let Some(bytes) = crate::blob::decode_hash(text)
    {
        return Sql::Blob(bytes.to_vec());
    }
    if crate::id::is_id_column(part.name, column)
        && let Json::String(text) = value
        && let Some(bytes) = crate::id::try_parse_id_bytes(text)
    {
        return Sql::Blob(bytes.to_vec());
    }
    sql_of(value)
}

fn sql_of(value: &Json) -> Sql {
    match value {
        Json::Null => Sql::Null,
        Json::Bool(flag) => Sql::Integer(i64::from(*flag)),
        Json::Number(number) => number.as_i64().map_or_else(
            || Sql::Real(number.as_f64().unwrap_or_default()),
            Sql::Integer,
        ),
        Json::String(text) => Sql::Text(text.clone()),
        other => Sql::Text(other.to_string()),
    }
}

fn same(left: Option<&Json>, right: Option<&Json>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => match (canonical_json(left), canonical_json(right)) {
            (Ok(left), Ok(right)) => left == right,
            _ => left == right,
        },
        (None, None) => true,
        _ => false,
    }
}

impl Writer<'_, '_, '_> {
    /// Put the record back in the home it had (`None`: the top level), when it may go there
    /// still: a live holder that may hold it, that is not inside the record. Otherwise the record
    /// stays where it is and `entity.parent_id` is named as kept.
    fn home(&mut self, wanted: Option<&str>) -> Result<()> {
        let connection = self.ctx.connection();
        let Some(found) = crate::commands::entity::find(connection, self.id)? else {
            return Ok(());
        };
        if crate::commands::entity::home_refusal(connection, found.kind, Some(self.id), wanted)?
            .is_some()
        {
            self.kept.push("entity.parent_id".to_owned());
            return Ok(());
        }
        if crate::commands::entity::move_home(self.ctx, self.id, wanted)? {
            self.changed = true;
        }
        Ok(())
    }

    /// Whether what `column` of `part` points at (in `value`) still exists.
    fn target_exists(&self, part: &Part, column: &str, value: &Json) -> Result<bool> {
        let Some((table, to)) = part.references.get(column) else {
            return Ok(true);
        };
        // A composite key's second half (`kind`) is checked with the first.
        if value.is_null() || to == "kind" || table == part.name {
            return Ok(true);
        }
        let found: bool = self.ctx.connection().query_row(
            &format!(
                "SELECT EXISTS (SELECT 1 FROM {} WHERE {} = ?1)",
                crate::log::quoted(table),
                crate::log::quoted(to)
            ),
            [sql_of_column(part, column, value)],
            |row| row.get(0),
        )?;
        Ok(found)
    }

    /// Set the columns of the entity's row in `part` that differ. `key` names the row among the
    /// entity's rows of a child table; `only` limits the columns.
    fn update(
        &mut self,
        part: &Part,
        wanted: &Json,
        held: &Json,
        key: &[(&str, Sql)],
        only: Option<&[&str]>,
    ) -> Result<()> {
        let mut sets = Vec::new();
        let mut values: Vec<Sql> = Vec::new();
        for column in &part.columns {
            let Some(value) = wanted.get(column) else {
                continue;
            };
            // A currency relabel has already rescaled the balance since we read `held`.
            let rescaled = part.name == "account"
                && column == "opening_minor"
                && wanted.get("currency") != held.get("currency");
            if only.is_some_and(|only| !only.contains(&column.as_str()))
                || (!rescaled && same(Some(value), held.get(column)))
            {
                continue;
            }
            if !self.target_exists(part, column, value)? {
                self.kept.push(format!("{}.{column}", part.name));
                continue;
            }
            values.push(sql_of_column(part, column, value));
            sets.push(format!(
                "{} = ?{}",
                crate::log::quoted(column),
                values.len()
            ));
            if part.name == "photo" && column == "taken_at" {
                sets.push(format!(
                    "effective_at = COALESCE(?{}, (SELECT created_at FROM entity WHERE id = photo.id))",
                    values.len()
                ));
            }
        }
        if sets.is_empty() {
            return Ok(());
        }
        let mut wheres = vec![format!(
            "{} = ?{}",
            crate::log::quoted(part.via()),
            values.len() + 1
        )];
        values.push(Sql::Blob(crate::id::parse_id_bytes(self.id)?.to_vec()));
        for (column, value) in key {
            values.push(value.clone());
            wheres.push(format!(
                "{} = ?{}",
                crate::log::quoted(column),
                values.len()
            ));
        }
        self.ctx.connection().execute(
            &format!(
                "UPDATE {} SET {} WHERE {}",
                crate::log::quoted(part.name),
                sets.join(", "),
                wheres.join(" AND ")
            ),
            rusqlite::params_from_iter(values),
        )?;
        self.changed = true;
        Ok(())
    }

    fn child(&mut self, part: &Part, wanted: &Json, held: &Json) -> Result<()> {
        if part.is_one() {
            return self.one(part, wanted, held);
        }
        let index = |rows: &Json| -> std::collections::BTreeMap<String, Json> {
            rows.as_array()
                .into_iter()
                .flatten()
                .map(|row| (key_of(part, row), row.clone()))
                .collect()
        };
        let (wanted_rows, held_rows) = (index(wanted), index(held));
        // Rows the version did not have go first, so a row it did have can take their place.
        for (key, row) in &held_rows {
            if !wanted_rows.contains_key(key) {
                self.delete(part, row)?;
            }
        }
        for (key, row) in &wanted_rows {
            match held_rows.get(key) {
                Some(held) => {
                    let keyed = key_values(part, row);
                    let keyed: Vec<(&str, Sql)> = keyed
                        .iter()
                        .map(|(column, value)| (column.as_str(), value.clone()))
                        .collect();
                    self.update(part, row, held, &keyed, None)?;
                }
                None => self.insert(part, row)?,
            }
        }
        Ok(())
    }

    fn one(&mut self, part: &Part, wanted: &Json, held: &Json) -> Result<()> {
        match (wanted.is_object(), held.is_object()) {
            (true, true) => self.update(part, wanted, held, &[], None),
            (true, false) => self.insert(part, wanted),
            (false, true) => self.delete(part, held),
            (false, false) => Ok(()),
        }
    }

    fn delete(&mut self, part: &Part, row: &Json) -> Result<()> {
        let keyed = key_values(part, row);
        let mut values: Vec<Sql> = vec![Sql::Blob(crate::id::parse_id_bytes(self.id)?.to_vec())];
        let mut wheres = vec![format!("{} = ?1", crate::log::quoted(part.via()))];
        for (column, value) in keyed {
            values.push(value);
            wheres.push(format!(
                "{} = ?{}",
                crate::log::quoted(&column),
                values.len()
            ));
        }
        self.ctx.connection().execute(
            &format!(
                "DELETE FROM {} WHERE {}",
                crate::log::quoted(part.name),
                wheres.join(" AND ")
            ),
            rusqlite::params_from_iter(values),
        )?;
        self.changed = true;
        Ok(())
    }

    fn insert(&mut self, part: &Part, row: &Json) -> Result<()> {
        let mut names = vec![crate::log::quoted(part.via())];
        let mut values: Vec<Sql> = vec![Sql::Blob(crate::id::parse_id_bytes(self.id)?.to_vec())];
        for column in &part.columns {
            let Some(value) = row.get(column) else {
                continue;
            };
            if !self.target_exists(part, column, value)? {
                // A row that points at something gone cannot come back; the rest can.
                self.kept
                    .push(format!("{}[{}]", part.name, key_of(part, row)));
                return Ok(());
            }
            names.push(crate::log::quoted(column));
            values.push(sql_of_column(part, column, value));
        }
        // A stamp a state does not keep (`OMITTED`: a child's `updated_at`) is the time of the
        // restore, from the vault's clock; the schema has no default for it.
        if super::shape::OMITTED
            .iter()
            .any(|(table, column, _)| *table == part.name && *column == "updated_at")
        {
            names.push(crate::log::quoted("updated_at"));
            values.push(Sql::Integer(
                crate::clock::parse_iso_ms(&self.ctx.now).unwrap_or_default(),
            ));
        }
        let mut marks: Vec<String> = (1..=values.len()).map(|n| format!("?{n}")).collect();
        // A Locker field's `item_type` is identity, mirrored from its item for the built-in
        // field check: the state omits it, so the restored row takes the item's own.
        if part.name == "locker_item_field" {
            names.push(crate::log::quoted("item_type"));
            marks.push("(SELECT type FROM locker_item WHERE id = ?1)".to_owned());
        }
        self.ctx.connection().execute(
            &format!(
                "INSERT INTO {} ({}) VALUES ({})",
                crate::log::quoted(part.name),
                names.join(", "),
                marks.join(", ")
            ),
            rusqlite::params_from_iter(values),
        )?;
        self.changed = true;
        Ok(())
    }
}

/// A child row's key columns and their values.
fn key_values(part: &Part, row: &Json) -> Vec<(String, Sql)> {
    part.key
        .iter()
        .map(|column| {
            (
                column.clone(),
                sql_of_column(part, column, row.get(column).unwrap_or(&Json::Null)),
            )
        })
        .collect()
}
