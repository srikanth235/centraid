//! The verbs every entity shares: retitle, move, trash, restore, purge, empty the trash.
//!
//! One implementation for every kind that allows it, refusing the kinds it does
//! not serve with a sentence. A kind's own create and edit commands live with
//! its app; these lines are the same for all of them
//! ([#1135](https://github.com/srikanth235/centraid/issues/1135)).
//!
//! ## One home
//!
//! Where a row sits is `entity.parent_id` and the kind of what holds it `entity.parent_kind`, for
//! every kind (a note's notebook, a document's folder, an event's calendar, a task's project,
//! section or parent task, a section's project, a project's area, a concept's parent). Which kind
//! may sit in which is the `home_shape` table, whether a kind may sit at the top is
//! `entity_kind.may_be_top`, and a home is never a loop (the `entity_home_is_acyclic` trigger).
//! [`move_home`] is the one path that changes it; [`home_refusal`] says in a sentence what the
//! database would refuse.

//!
//! ## What a trash takes, and what a purge does with what points at an entity
//!
//! - **A holder takes what it holds to the trash with it** and brings it back with it: a
//!   notebook's notes, a folder's documents, a task list's tasks, a calendar's events, a task's
//!   subtasks, an account's lines, a photo or document captured inside an item, and the touches
//!   with or about one person alone (a person's contact points and dates are their own rows and go
//!   with them; their notes, workouts, events, photos, documents, payments and Locker items stay). A row
//!   the trash took has `trashed_by` naming the holder that took it (its direct holder, so nested
//!   holders name each other); a row trashed on its own has none. **No timestamp is compared**:
//!   restoring a holder brings back the rows that name it, and the rows that name those, and
//!   nothing else, so a row trashed on its own earlier stays in the trash.
//! - **A row whose holder is in the trash is not restored on its own** ([`pre_restore`]): it is
//!   inside something that is gone, and the sentence says which holder to restore first. Nothing
//!   is lost and nothing sits visible in a trashed home.
//! - **A purge removes the contents before the holder**: the rows naming it in `trashed_by`, and
//!   theirs in turn. What else pointed at it is [`PURGE_RULES`]: a held row that may sit at the top
//!   moves there, one that needs a home makes the purge refuse with a sentence; a place, an origin
//!   or a copy it was made from is let go; a line or a reading cannot outlive its account or
//!   person.
//! - **A calendar is a holder too**, and the vault's own calendar (the one every vault is
//!   founded with) is never trashed.
//! - **A row past its `purge_at` is emptied by the launch pass**
//!   (`Vault::empty_overdue_trash`) and restores until then.
//! - **`entity.n` is never reused** (the table is `AUTOINCREMENT`): a purged item's row number
//!   is not given to a new one, so a search index never shows a purged item's words under it.

use rusqlite::{Connection, OptionalExtension};
use std::collections::HashSet;

use crate::commands::{CommandCondition, CommandCtx, CommandDefinition, Idempotency, Risk};
use crate::error::{Result, VaultError};
use crate::model::{DEFAULT_CALENDAR_ID, Kind};

/// How long a trashed entity waits before a sweep may purge it.
pub const TRASH_DAYS: i64 = 30;

/// One entity, as the shared verbs see it.
#[derive(Debug, Clone)]
pub(crate) struct Found {
    pub id: String,
    pub kind: Kind,
    pub title: String,
    pub deleted_at: Option<String>,
}

/// The entity with this id, if there is one.
pub(crate) fn find(connection: &Connection, id: &str) -> Result<Option<Found>> {
    let Some(id_bytes) = crate::id::try_parse_id_bytes(id) else {
        return Ok(None);
    };
    let row: Option<(String, String, Option<i64>)> = connection
        .query_row(
            "SELECT kind, title, deleted_at FROM entity WHERE id = ?1",
            [id_bytes],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    Ok(row.and_then(|(kind, title, deleted_at)| {
        Kind::parse(&kind).map(|kind| Found {
            id: id.to_owned(),
            kind,
            title,
            deleted_at: deleted_at.map(crate::clock::format_iso_ms),
        })
    }))
}

/// The entity, or the sentence a precondition says when there is none.
pub(crate) fn lookup(
    connection: &Connection,
    id: &str,
) -> Result<std::result::Result<Found, String>> {
    Ok(find(connection, id)?.ok_or_else(|| format!("there is nothing with the id `{id}`")))
}

/// The entity, when it is there and not in the trash.
pub(crate) fn lookup_live(
    connection: &Connection,
    id: &str,
) -> Result<std::result::Result<Found, String>> {
    let found = match lookup(connection, id)? {
        Ok(found) if found.deleted_at.is_some() => found,
        other => return Ok(other),
    };
    let title = if found.kind == Kind::Note && found.title.trim().is_empty() {
        connection.query_row(
            "SELECT sort_title FROM note WHERE id = ?1",
            [crate::id::parse_id_bytes(id)?],
            |row| row.get(0),
        )?
    } else {
        found.title
    };
    Ok(Err(if title.trim().is_empty() {
        format!("Restore this {} from Trash first.", found.kind.noun())
    } else {
        format!("Restore “{title}” from Trash first.")
    }))
}

// ---------------------------------------------------------------------------
// A save that says which revision it replaces (#1185)
// ---------------------------------------------------------------------------

/// The predicate a guarded save is refused with when the record changed since the screen read
/// it. A screen branches on it; the member never sees it.
pub const STALE_REVISION: &str = "stale_revision";

/// The predicate a guarded save is refused with when the record is in the trash.
pub const STALE_TRASHED: &str = "stale_trashed";

/// The revision a save says it replaces, when it says one. Absent is today's behaviour (the
/// assistant, a follow pass and the shared verbs name none).
fn expected_rev(ctx: &CommandCtx<'_, '_>) -> Option<i64> {
    ctx.input
        .get("expected_rev")
        .and_then(serde_json::Value::as_i64)
}

/// The record a guarded save is of: `id`, or the one line a
/// command that files many (`ids`) was given. A save of several records names no revision, so
/// none is held to one.
fn subject<'a>(ctx: &'a CommandCtx<'_, '_>) -> Option<&'a str> {
    ctx.optional_str("id")
        .or_else(|| match ctx.input.get("ids")?.as_array()?.as_slice() {
            [only] => only.as_str(),
            _ => None,
        })
}

fn stale_trashed(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let (Some(_), Some(id)) = (expected_rev(ctx), subject(ctx)) else {
        return Ok(None);
    };
    Ok(find(ctx.connection(), id)?
        .filter(|found| found.deleted_at.is_some())
        .map(|found| format!("“{}” was moved to the trash", found.title)))
}

fn stale_revision(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let (Some(expected), Some(id)) = (expected_rev(ctx), subject(ctx)) else {
        return Ok(None);
    };
    if find(ctx.connection(), id)?.is_none() {
        return Ok(None);
    }
    Ok(
        (crate::history::edit_version(ctx.connection(), id)? != expected)
            .then(|| "It changed somewhere else since you opened it".to_owned()),
    )
}

/// THE GUARD of a save that names `expected_rev`: refused as [`STALE_TRASHED`] when the record
/// is in the trash and as [`STALE_REVISION`] when its monotonic edit version is not the one named.
/// Put it first among a command's preconditions; with no `expected_rev` it holds. The command's
/// schema carries the optional `expected_rev` (an integer, 0 or more), and its handler answers
/// [`rev_after`].
pub(crate) const STALE_GUARD: [CommandCondition; 2] = [
    CommandCondition {
        predicate: STALE_TRASHED,
        check: stale_trashed,
    },
    CommandCondition {
        predicate: STALE_REVISION,
        check: stale_revision,
    },
];

/// The monotonic edit version a guarded save leaves: put in its output as `rev` when the save
/// named one, so the next save names it.
pub(crate) fn rev_after(ctx: &CommandCtx<'_, '_>, id: &str) -> Result<Option<i64>> {
    if expected_rev(ctx).is_none() {
        return Ok(None);
    }
    Ok(Some(crate::history::edit_version_after(
        ctx.connection(),
        id,
    )?))
}

/// A guarded save's answer: `answer` with `rev` added when the save named an `expected_rev`.
pub(crate) fn with_rev(
    ctx: &CommandCtx<'_, '_>,
    id: &str,
    mut answer: serde_json::Value,
) -> Result<serde_json::Value> {
    if let Some(rev) = rev_after(ctx, id)? {
        answer["rev"] = rev.into();
    }
    Ok(answer)
}

/// A handler's view of the same: the entity must be there, because the
/// precondition said so.
pub(crate) fn require(connection: &Connection, id: &str) -> Result<Found> {
    find(connection, id)?.ok_or_else(|| VaultError::Invariant {
        context: format!("`{id}` is not an entity, and a precondition said it was"),
    })
}

/// Whether the vault's self person is this entity: the one person nothing may
/// follow, trash, merge away or purge. Every path that could take the owner
/// asks here, so there is one answer ([#1146](https://github.com/srikanth235/centraid/issues/1146)).
pub(crate) fn is_self(connection: &Connection, id: &str) -> Result<bool> {
    let Some(id_bytes) = crate::id::try_parse_id_bytes(id) else {
        return Ok(false);
    };
    Ok(connection
        .query_row("SELECT self_id = ?1 FROM vault", [id_bytes], |row| {
            row.get(0)
        })
        .optional()?
        .unwrap_or(false))
}

pub(crate) fn count(connection: &Connection, sql: &str, id: &str) -> Result<i64> {
    let id_bytes = crate::id::parse_id_bytes(id)?;
    Ok(connection.query_row(sql, [id_bytes], |row| row.get(0))?)
}

fn ids(connection: &Connection, sql: &str, id: &str) -> Result<Vec<String>> {
    let id_bytes = crate::id::parse_id_bytes(id)?;
    Ok(connection
        .prepare_cached(sql)?
        .query_map([id_bytes], |row| crate::id::get_id(row, 0))?
        .collect::<rusqlite::Result<Vec<_>>>()?)
}

/// What a holder holds that is still live: the rows in its home, then what a kind holds without a
/// home column. These follow it to the trash.
fn held(connection: &Connection, holder: &Found) -> Result<Vec<String>> {
    // What sits in the holder's home, then what a kind holds without a home column.
    let mut held = ids(
        connection,
        "SELECT id FROM entity WHERE parent_id = ?1 AND deleted_at IS NULL ORDER BY n",
        &holder.id,
    )?;
    let mut included: HashSet<String> = held.iter().cloned().collect();
    let more = match holder.kind {
        // An account's lines.
        Kind::Account => Some(
            "SELECT t.id FROM txn t JOIN entity e ON e.id = t.id
              WHERE t.account_id = ?1 AND e.deleted_at IS NULL",
        ),
        // The touches with or about one person and no one else. Everything else joined to them is
        // the member's own and stays (a note, a workout, an event, a task, a document, a line, a
        // photograph, a Locker item): **an allow-list**, so a kind the model learns to join to a
        // person is kept until someone decides otherwise. `depicts` never cascades.
        Kind::Person => Some(
            "SELECT e.from_id FROM edge e JOIN entity f ON f.id = e.from_id
              WHERE e.to_id = ?1 AND e.rel IN ('about', 'with')
                AND f.kind = 'touch' AND f.deleted_at IS NULL
                AND NOT EXISTS (SELECT 1 FROM edge o WHERE o.from_id = e.from_id
                                   AND o.rel IN ('about', 'with') AND o.to_id <> ?1)",
        ),
        _ => None,
    };
    if let Some(sql) = more {
        for id in ids(connection, sql, &holder.id)? {
            if included.insert(id.clone()) {
                held.push(id);
            }
        }
    }
    Ok(held)
}

/// The live entity closure `trash_one` would take with `id`, including the root.
/// Undo uses this to preflight every descendant of an imported holder before
/// it is allowed to cascade a trash operation.
pub(crate) fn trash_closure(
    connection: &Connection,
    id: &str,
    limit: usize,
) -> Result<Vec<String>> {
    let root = require(connection, id)?;
    let mut seen = std::collections::BTreeSet::from([id.to_owned()]);
    let mut stack = vec![root];
    while let Some(holder) = stack.pop() {
        for member in held(connection, &holder)? {
            if is_self(connection, &member)? || !seen.insert(member.clone()) {
                continue;
            }
            if seen.len() > limit {
                return Ok(seen.into_iter().collect());
            }
            if let Some(found) = find(connection, &member)? {
                stack.push(found);
            }
        }
    }
    Ok(seen.into_iter().collect())
}

/// How many live rows a holder takes to the trash with it: the count a notebook's, folder's,
/// account's or task list's delete confirm names. Zero for a row that holds nothing.
///
/// # Errors
/// SQLite's refusal, or an id that is no entity.
pub fn held_count(connection: &Connection, id: &str) -> Result<i64> {
    let found = require(connection, id)?;
    let mut counted = 0;
    let mut seen = HashSet::from([id.to_owned()]);
    let mut frontier = vec![found];
    while let Some(holder) = frontier.pop() {
        for member in held(connection, &holder)? {
            if !seen.insert(member.clone()) {
                continue;
            }
            counted += 1;
            if let Some(member) = find(connection, &member)? {
                frontier.push(member);
            }
        }
    }
    Ok(counted)
}

// ---------------------------------------------------------------------------
// One home (A19)
// ---------------------------------------------------------------------------

/// What a merge does with the rows homed in the one that goes: they are homed in the one that
/// stays (a capture filed inside a person, a tag inside a tag), so the purge that follows detaches
/// nothing. When the survivor itself sits somewhere under the loser it first takes the loser's
/// place, so the home cannot loop. Returns how many rows moved.
///
/// # Errors
/// SQLite's refusal.
pub(crate) fn repoint_homes(ctx: &CommandCtx<'_, '_>, loser: &str, winner: &str) -> Result<usize> {
    let loser_bytes = crate::id::parse_id_bytes(loser)?;
    let winner_bytes = crate::id::parse_id_bytes(winner)?;
    let connection = ctx.connection();
    let (parent, parent_kind): (Option<Vec<u8>>, Option<String>) = connection.query_row(
        "SELECT parent_id, parent_kind FROM entity WHERE id = ?1",
        [loser_bytes],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let under: bool = connection.query_row(
        "WITH RECURSIVE up(id) AS (
           SELECT parent_id FROM entity WHERE id = ?1
           UNION SELECT e.parent_id FROM entity e JOIN up ON e.id = up.id
            WHERE e.parent_id IS NOT NULL)
         SELECT EXISTS (SELECT 1 FROM up WHERE id = ?2)",
        [winner_bytes, loser_bytes],
        |row| row.get(0),
    )?;
    if under {
        connection.execute(
            "UPDATE entity SET parent_id = ?2, parent_kind = ?3 WHERE id = ?1",
            rusqlite::params![winner_bytes, parent, parent_kind],
        )?;
        ctx.touch(winner)?;
    }
    let moved = ids(
        connection,
        "SELECT id FROM entity WHERE parent_id = ?1 ORDER BY n",
        loser,
    )?;
    connection.execute(
        "UPDATE entity SET parent_id = ?2, parent_kind = (SELECT kind FROM entity WHERE id = ?2)
          WHERE parent_id = ?1",
        [loser_bytes, winner_bytes],
    )?;
    for id in &moved {
        ctx.touch(id)?;
    }
    Ok(moved.len())
}

/// A sentence when a row of `kind` cannot sit in `parent` (`None`: at the top level): the home is
/// not there or is in the trash, its kind is not one the `home_shape` table allows, the row would
/// end up inside itself, or the kind needs a home and none was named. The database refuses each
/// of these rows too (`entity`'s keys and the `entity_home_is_acyclic` trigger); this says it in
/// a sentence first. `id` is the row being moved, and none for a row about to be made.
pub(crate) fn home_refusal(
    connection: &Connection,
    kind: Kind,
    id: Option<&str>,
    parent: Option<&str>,
) -> Result<Option<String>> {
    let Some(parent_id) = parent else {
        if kind.spec().may_be_top {
            return Ok(None);
        }
        let homes: Vec<String> = connection
            .prepare_cached("SELECT home_kind FROM home_shape WHERE kind = ?1 ORDER BY home_kind")?
            .query_map([kind.as_str()], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let homes: Vec<String> = homes
            .iter()
            .map(|home| Kind::parse(home).map_or_else(|| home.clone(), Kind::noun))
            .collect();
        return Ok(Some(format!(
            "That {} has to go in a {}.",
            kind.noun(),
            homes.join(" or a ")
        )));
    };
    let parent = match lookup_live(connection, parent_id)? {
        Ok(parent) => parent,
        Err(sentence) => return Ok(Some(sentence)),
    };
    let parent_bytes = crate::id::parse_id_bytes(parent_id)?;
    let allowed: bool = connection.query_row(
        "SELECT EXISTS (SELECT 1 FROM home_shape WHERE kind = ?1 AND home_kind = ?2)",
        [kind.as_str(), parent.kind.as_str()],
        |row| row.get(0),
    )?;
    if !allowed {
        return Ok(Some(format!(
            "That {} can’t go inside a {}.",
            kind.noun(),
            parent.kind.noun()
        )));
    }
    if kind == Kind::Goal
        && let Some(id) = id
    {
        let same_currency: bool = connection.query_row(
            "SELECT a.currency = b.currency FROM entity e JOIN account a ON a.id=e.parent_id
             JOIN account b ON b.id=?2 WHERE e.id=?1",
            rusqlite::params![crate::id::parse_id_bytes(id)?, parent_bytes],
            |row| row.get(0),
        )?;
        if !same_currency {
            return Ok(Some(
                "Choose an account in the same currency as the goal.".to_owned(),
            ));
        }
    }
    let shallow = |kind: &str, home: &str| -> Result<bool> {
        Ok(connection.query_row(
            "SELECT EXISTS (SELECT 1 FROM home_shape WHERE kind = ?1 AND home_kind = ?2 AND shallow = 1)",
            [kind, home],
            |row| row.get(0),
        )?)
    };
    if shallow(kind.as_str(), parent.kind.as_str())? {
        let parent_is_nested: bool = connection.query_row(
            "SELECT EXISTS (SELECT 1 FROM entity p JOIN home_shape h
                              ON h.kind = p.kind AND h.home_kind = p.parent_kind AND h.shallow = 1
                             WHERE p.id = ?1)",
            [parent_bytes],
            |row| row.get(0),
        )?;
        if parent_is_nested {
            return Ok(Some(format!(
                "“{}” is already a subtask, so it can’t have subtasks.",
                parent.title
            )));
        }
        if let Some(id) = id {
            let id_bytes = crate::id::parse_id_bytes(id)?;
            let has_nested: bool = connection.query_row(
                "SELECT EXISTS (SELECT 1 FROM entity c JOIN home_shape h
                                  ON h.kind = c.kind AND h.home_kind = c.parent_kind AND h.shallow = 1
                                 WHERE c.parent_id = ?1)",
                [id_bytes],
                |row| row.get(0),
            )?;
            if has_nested {
                return Ok(Some(
                    "A reminder with subtasks can’t become a subtask.".to_owned(),
                ));
            }
        }
    }
    if let Some(id) = id {
        let id_bytes = crate::id::parse_id_bytes(id)?;
        // Climb from the new home: finding the row itself means it would end up inside itself.
        let inside: bool = connection.query_row(
            "WITH RECURSIVE up(id) AS (
               SELECT ?1 UNION SELECT e.parent_id FROM entity e JOIN up ON e.id = up.id
                WHERE e.parent_id IS NOT NULL)
             SELECT EXISTS (SELECT 1 FROM up WHERE id = ?2)",
            [parent_bytes, id_bytes],
            |row| row.get(0),
        )?;
        if inside {
            return Ok(Some(format!("“{}” can’t go inside itself.", parent.title)));
        }
    }
    Ok(None)
}

/// THE ONE PATH THAT MOVES A ROW: a note to another notebook, a document to a folder, a task to a
/// section, a container or a concept to another holder, anything to the top level. Whether it may
/// is [`home_refusal`]'s (the database says the same). Returns whether the home changed; a move to
/// where the row already is writes nothing.
pub(crate) fn move_home(ctx: &CommandCtx<'_, '_>, id: &str, parent: Option<&str>) -> Result<bool> {
    let id_bytes = crate::id::parse_id_bytes(id)?;
    let parent_bytes = crate::id::parse_opt_id_bytes(parent)?;
    // Filing keeps the old host's attachment. Returning to it consumes only a link
    // made by filing, preserving any independently added attachment through undo.
    ctx.connection().execute(
        "INSERT INTO edge (from_id, rel, to_id, created_at, from_filing)
         SELECT parent_id, 'attached', id, ?3, 1 FROM entity
          WHERE id = ?1 AND kind IN ('document', 'photo')
            AND parent_kind <> 'folder' AND parent_id IS NOT ?2
         ON CONFLICT DO NOTHING",
        rusqlite::params![id_bytes, parent_bytes, ctx.now_ms],
    )?;
    if let Some(owner) = parent_bytes {
        ctx.connection().execute(
            "DELETE FROM edge WHERE from_id=?1 AND rel='attached' AND to_id=?2 AND from_filing=1",
            rusqlite::params![owner, id_bytes],
        )?;
    }
    let changed = ctx.connection().execute(
        "UPDATE entity
            SET parent_id = ?2, parent_kind = (SELECT kind FROM entity WHERE id = ?2)
          WHERE id = ?1 AND parent_id IS NOT ?2",
        rusqlite::params![id_bytes, parent_bytes],
    )?;
    if changed > 0 {
        ctx.touch(id)?;
        let note: bool = ctx.connection().query_row(
            "SELECT EXISTS (SELECT 1 FROM note WHERE id = ?1 AND teaching_starter = 1)",
            [id_bytes],
            |row| row.get(0),
        )?;
        if note {
            crate::commands::note::clear_teaching_starter(ctx, id)?;
        }
    }
    Ok(changed > 0)
}

fn pre_move(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let found = match lookup_live(ctx.connection(), ctx.required_str("id")?)? {
        Ok(found) => found,
        Err(sentence) => return Ok(Some(sentence)),
    };
    if is_self(ctx.connection(), &found.id)? {
        return Ok(Some("You can’t delete your own card.".to_owned()));
    }
    home_refusal(
        ctx.connection(),
        found.kind,
        Some(&found.id),
        ctx.optional_str("parent_id"),
    )
}

#[derive(serde::Deserialize)]
struct MoveInput {
    parent_id: Option<String>,
}

fn pre_move_each(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    ctx.check_each(pre_move)
}

/// `entity.move`: any row to another home, or to the top level.
fn move_entity(ctx: &CommandCtx<'_, '_>) -> Result<serde_json::Value> {
    let input: MoveInput = ctx.parse_input()?;
    let ids = ctx.target_ids();
    let mut moved = Vec::new();
    for id in &ids {
        if move_home(ctx, id, input.parent_id.as_deref())? {
            moved.push(id.clone());
        }
    }
    Ok(serde_json::json!({ "id": ids.first(), "moved": !moved.is_empty(), "moved_ids": moved }))
}

// ---------------------------------------------------------------------------
// What a purge does with what points at an entity
// ---------------------------------------------------------------------------

/// What a purge does with a pointer the engine would refuse to delete out from under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PurgeRule {
    /// The referrer lets go of its target (the pointer becomes NULL): a photograph's place, the
    /// photograph it was edited from.
    Detach,
    /// The referrer is purged with its target: it cannot outlive it (an account's line, a
    /// person's reading).
    Purge,
    /// The purge refuses with a sentence while the referrer exists ([`purge_refusal`]).
    Refuse,
    /// The origin's follow ends with its target.
    Forget,
    /// What the target held. What the trash took with it is gone first (`trashed_by`). Everything
    /// else still homed in a holder that is in the trash goes too (it is in the trash with it);
    /// a holder that has no trash lets what may sit at the top move there and purges the rest.
    /// A purge is never refused for what its target holds.
    Home,
    /// The referrer's own row goes and nothing else: a split filed under a purged category. Money
    /// first files the parts again under a live group. Without a live group, any transaction part
    /// in the category subtree blocks the purge until the member reassigns it
    /// ([`crate::commands::txn::refile_parts_of`]).
    Drop,
}

/// Every foreign key into an entity (or a kind's table) that deletes nothing itself
/// (`ON DELETE NO ACTION`), and what a purge does about it: `(table, the key's columns as
/// PRAGMA foreign_key_list states them, rule)`.
///
/// `tests/purge_rules.rs` derives the same list from the founded file and requires it equal, so a
/// pointer added to the schema without a purge rule fails there and not in a member's vault.
pub const PURGE_RULES: &[(&str, &str, PurgeRule)] = &[
    ("entity", "parent_id,parent_kind", PurgeRule::Home),
    ("event", "place_id", PurgeRule::Detach),
    ("occurrence", "place_id", PurgeRule::Detach),
    ("origin", "fills,fills_kind", PurgeRule::Forget),
    ("photo", "edited_from", PurgeRule::Detach),
    ("photo", "place_id", PurgeRule::Detach),
    ("reading", "person_id", PurgeRule::Purge),
    ("source", "entity_id,entity_kind", PurgeRule::Detach),
    ("activity", "place_id", PurgeRule::Detach),
    ("activity", "type_id,type_kind", PurgeRule::Refuse),
    ("txn", "account_id", PurgeRule::Purge),
    ("txn_split", "category_id,category_kind", PurgeRule::Drop),
    ("vault", "self_id,self_kind", PurgeRule::Refuse),
];

/// A sentence when this is one of the two rows a vault cannot do without: its owner, and the
/// calendar it is founded with. Neither is trashed, purged or merged away.
pub(crate) fn protected(connection: &Connection, found: &Found) -> Result<Option<String>> {
    if is_self(connection, &found.id)? {
        return Ok(Some("You can’t delete your own card.".to_owned()));
    }
    if found.id == DEFAULT_CALENDAR_ID {
        return Ok(Some(
            "This is your first calendar, so it can’t be removed.".to_owned(),
        ));
    }
    Ok(None)
}

/// Category children are the only held rows whose purge destination is their parent category.
/// Reuse the normal purge-child planner to collect just that category subtree before checking the
/// final group destination; no row is changed during this preflight.
fn category_purge_scope(connection: &Connection, root: &str) -> Result<Vec<String>> {
    let mut categories = Vec::new();
    let mut pending = vec![root.to_owned()];
    let mut seen = HashSet::new();
    while let Some(id) = pending.pop() {
        if !seen.insert(id.clone()) {
            continue;
        }
        let Some(found) = find(connection, &id)? else {
            continue;
        };
        if found.kind != Kind::Category {
            continue;
        }
        categories.push(id.clone());
        for child in purge_children(connection, &id, &found, None)? {
            if find(connection, &child)?.is_some_and(|child| child.kind == Kind::Category) {
                pending.push(child);
            }
        }
    }
    Ok(categories)
}

/// A sentence when this kind of entity cannot be purged as it stands.
fn purge_refusal(
    connection: &Connection,
    found: &Found,
    due_by: Option<i64>,
    remaining: Option<usize>,
) -> Result<Option<String>> {
    if let Some(sentence) = protected(connection, found)? {
        return Ok(Some(sentence));
    }
    if found.kind == Kind::Account {
        let account = crate::id::parse_id_bytes(&found.id)?;
        let limit = remaining.and_then(|n| i64::try_from(n).ok()).unwrap_or(-1);
        let protected: bool = connection.query_row(
            "SELECT EXISTS (
                SELECT 1 FROM (SELECT id FROM txn WHERE account_id = ?1 LIMIT ?2) t
                JOIN entity e ON e.id = t.id
                WHERE e.deleted_at IS NULL OR e.purge_at > ?3
            )",
            rusqlite::params![account, limit, due_by],
            |row| row.get(0),
        )?;
        if protected {
            return Ok(Some(format!(
                "This account has a restored transaction. Restore “{}” before deleting it.",
                found.title
            )));
        }
    }
    if found.kind == Kind::Category {
        let found_bytes = crate::id::parse_id_bytes(&found.id)?;
        let live_group: Option<String> = connection
            .query_row(
                "SELECT g.id FROM entity c JOIN entity g ON g.id = c.parent_id
                  WHERE c.id = ?1 AND g.deleted_at IS NULL",
                [found_bytes],
                |row| crate::id::get_id(row, 0),
            )
            .optional()?;
        if live_group.is_none() {
            let scope = category_purge_scope(connection, &found.id)?;
            let affected = crate::commands::txn::ungrouped_purge_transactions(connection, &scope)?;
            if affected > 0 {
                return Ok(Some(format!(
                    "“{}” is used in {affected} {}. Reassign their parts before permanently deleting this category.",
                    found.title,
                    if affected == 1 {
                        "transaction"
                    } else {
                        "transactions"
                    }
                )));
            }
        }
    }
    for (table, columns, rule) in PURGE_RULES {
        let first = columns.split(',').next().unwrap_or_default();
        match (rule, *table) {
            (PurgeRule::Refuse, "vault") => {}
            (PurgeRule::Refuse, table) => {
                let used = count(
                    connection,
                    &format!("SELECT COUNT(*) FROM {table} WHERE {first} = ?1"),
                    &found.id,
                )?;
                if used > 0 {
                    return Ok(Some(format!(
                        "{used} {} use “{}”; change them first",
                        if used == 1 { "activity" } else { "activities" },
                        found.title
                    )));
                }
            }
            _ => {}
        }
    }
    Ok(None)
}

pub(crate) fn trash_stamp(ctx: &CommandCtx<'_, '_>) -> Result<(i64, i64)> {
    Ok((ctx.now_ms, ctx.now_ms + TRASH_DAYS * 86_400_000))
}

/// Trash one entity at `(deleted_at, purge_at)`; what it holds follows it, each row naming its own
/// holder in `trashed_by`.
///
/// **The owner's person is refused by every path** (a follower's absence, a
/// merge, a member's trash): this is the one place that takes anything to the
/// trash. A member of a holder that is the owner is left where it is.
pub(crate) fn trash_one(
    ctx: &CommandCtx<'_, '_>,
    id: &str,
    stamp: &(i64, i64),
    trashed: &mut Vec<String>,
) -> Result<()> {
    if is_self(ctx.connection(), id)? {
        return Err(crate::error::VaultError::Refused {
            sentence: "You can’t delete your own card.".to_owned(),
        });
    }
    trash_row(ctx, id, None, stamp, trashed)
}

fn trash_row(
    ctx: &CommandCtx<'_, '_>,
    id: &str,
    by: Option<&str>,
    stamp: &(i64, i64),
    trashed: &mut Vec<String>,
) -> Result<()> {
    let found = require(ctx.connection(), id)?;
    let id_bytes = crate::id::parse_id_bytes(id)?;
    let by_bytes = crate::id::parse_opt_id_bytes(by)?;
    ctx.connection().execute(
        "UPDATE entity SET deleted_at = ?2, purge_at = ?3, trashed_by = ?4 WHERE id = ?1",
        rusqlite::params![id_bytes, stamp.0, stamp.1, by_bytes],
    )?;
    if found.kind == Kind::Touch {
        crate::commands::touch::refresh_last_touch_for_touch(ctx.connection(), id)?;
    }
    trashed.push(id.to_owned());
    // Only what is still live follows: a row trashed on its own earlier stays what it was, and
    // so stays out of this holder's restore.
    for member in held(ctx.connection(), &found)? {
        if !is_self(ctx.connection(), &member)? {
            trash_row(ctx, &member, Some(id), stamp, trashed)?;
        }
    }
    Ok(())
}

/// Entity rows whose purge must happen before this row. `empty_trash` uses the same dependency
/// graph to pick bounded leaf work; `purge_one` uses it to retain contents-before-holder order.
fn purge_children(
    connection: &Connection,
    id: &str,
    found: &Found,
    stop_after: Option<usize>,
) -> Result<Vec<String>> {
    let id_bytes = crate::id::parse_id_bytes(id)?;
    let query_ids = |sql: &str| -> Result<Vec<String>> {
        if let Some(limit) = stop_after {
            let sql = format!("{sql} LIMIT ?2");
            Ok(connection
                .prepare_cached(&sql)?
                .query_map(
                    rusqlite::params![id_bytes, limit.saturating_add(1) as i64],
                    |row| crate::id::get_id(row, 0),
                )?
                .collect::<rusqlite::Result<Vec<_>>>()?)
        } else {
            ids(connection, sql, id)
        }
    };
    let mut children = Vec::new();
    let mut seen = HashSet::new();
    extend_unique(
        &mut children,
        &mut seen,
        query_ids("SELECT id FROM entity WHERE trashed_by = ?1 ORDER BY n DESC")?,
    );
    if stop_after.is_some_and(|limit| children.len() > limit) {
        return Ok(children);
    }
    for (table, columns, rule) in PURGE_RULES {
        let first = columns.split(',').next().unwrap_or_default();
        match rule {
            PurgeRule::Purge => extend_unique(
                &mut children,
                &mut seen,
                query_ids(&format!("SELECT id FROM {table} WHERE {first} = ?1"))?,
            ),
            PurgeRule::Home => {
                let sql = if stop_after.is_some() {
                    "SELECT e.id FROM entity e JOIN entity_kind k ON k.code = e.kind
                      WHERE e.parent_id = ?1 AND (?2 OR k.may_be_top = 0 OR (e.kind IN ('document','photo') AND e.parent_kind <> 'folder'))
                      ORDER BY e.n DESC LIMIT ?3"
                } else {
                    "SELECT e.id FROM entity e JOIN entity_kind k ON k.code = e.kind
                      WHERE e.parent_id = ?1 AND (?2 OR k.may_be_top = 0 OR (e.kind IN ('document','photo') AND e.parent_kind <> 'folder'))
                      ORDER BY e.n DESC"
                };
                let held: Vec<String> = if let Some(limit) = stop_after {
                    connection
                        .prepare_cached(sql)?
                        .query_map(
                            rusqlite::params![
                                id_bytes,
                                found.deleted_at.is_some(),
                                limit.saturating_add(1) as i64
                            ],
                            |row| crate::id::get_id(row, 0),
                        )?
                        .collect::<rusqlite::Result<_>>()?
                } else {
                    connection
                        .prepare_cached(sql)?
                        .query_map(
                            rusqlite::params![id_bytes, found.deleted_at.is_some()],
                            |row| crate::id::get_id(row, 0),
                        )?
                        .collect::<rusqlite::Result<_>>()?
                };
                extend_unique(&mut children, &mut seen, held);
            }
            PurgeRule::Detach | PurgeRule::Drop | PurgeRule::Forget | PurgeRule::Refuse => {}
        }
        if stop_after.is_some_and(|limit| children.len() > limit) {
            return Ok(children);
        }
    }
    Ok(children)
}

fn extend_unique(into: &mut Vec<String>, seen: &mut HashSet<String>, rows: Vec<String>) {
    for child in rows {
        if seen.insert(child.clone()) {
            into.push(child);
        }
    }
}

/// Whether a complete purge dependency closure fits in `remaining` entity rows. Every child query
/// stops after `remaining + 1`, so a very large holder is refused for this limited pass without
/// materializing its full subtree.
fn purge_closure_fits(connection: &Connection, id: &str, remaining: usize) -> Result<bool> {
    let mut seen = HashSet::new();
    let mut stack = vec![id.to_owned()];
    while let Some(current) = stack.pop() {
        if !seen.insert(current.clone()) {
            continue;
        }
        if seen.len() > remaining {
            return Ok(false);
        }
        let Some(found) = find(connection, &current)? else {
            continue;
        };
        let children = purge_children(connection, &current, &found, Some(remaining - seen.len()))?;
        if seen.len().saturating_add(children.len()) > remaining {
            return Ok(false);
        }
        stack.extend(children);
    }
    Ok(true)
}

/// A due Person's reading rows are a `PurgeRule` dependency but are not themselves trashed with
/// the person. Remove only the indexed prefix that fits this maintenance batch; the person stays
/// due and the next pass reads the new prefix after these rows have gone.
fn purge_person_reading_prefix(
    ctx: &CommandCtx<'_, '_>,
    person_id: &str,
    limit: usize,
    purged: &mut Vec<String>,
) -> Result<()> {
    let person_bytes = crate::id::parse_id_bytes(person_id)?;
    let readings: Vec<String> = ctx
        .connection()
        .prepare_cached(
            "SELECT id FROM reading INDEXED BY reading_by_person
              WHERE person_id = ?1 ORDER BY metric, at, id LIMIT ?2",
        )?
        .query_map(rusqlite::params![person_bytes, limit as i64], |row| {
            crate::id::get_id(row, 0)
        })?
        .collect::<rusqlite::Result<_>>()?;
    for reading_id in readings {
        purge_one(ctx, &reading_id, purged)?;
    }
    Ok(())
}

/// Purge one entity, contents first: what the trash took with it (and theirs in turn), then
/// [`PURGE_RULES`] for whatever else pointed at it.
pub(crate) fn purge_one(
    ctx: &CommandCtx<'_, '_>,
    id: &str,
    purged: &mut Vec<String>,
) -> Result<()> {
    let connection = ctx.connection();
    // A holder can contain an arbitrarily large number of rows. Walk that graph explicitly in
    // post-order so neither a deep home chain nor a wide account/person cascade consumes the Rust
    // call stack. `seen` also prevents a malformed or multiply referenced graph from scheduling a
    // row more than once; the schema's own foreign keys still decide whether its deletion is valid.
    let mut stack = vec![(id.to_owned(), false)];
    let mut seen = HashSet::from([id.to_owned()]);
    while let Some((current, expanded)) = stack.pop() {
        let Some(found) = find(connection, &current)? else {
            continue;
        };
        if !expanded {
            if found.kind == Kind::Tag {
                crate::commands::note::retag_notes(ctx, &current, &found.title, None)?;
            }
            let children = purge_children(connection, &current, &found, None)?;
            stack.push((current, true));
            for child in children.into_iter().rev() {
                if seen.insert(child.clone()) {
                    stack.push((child, false));
                }
            }
            continue;
        }

        let id = current.as_str();
        let id_bytes = crate::id::parse_id_bytes(id)?;
        for (table, columns, rule) in PURGE_RULES {
            let first = columns.split(',').next().unwrap_or_default();
            match rule {
                PurgeRule::Detach => {
                    if *table == "source" {
                        crate::commands::follow::merge::tombstone_sources_for_entity(
                            connection, &id_bytes,
                        )?;
                    } else {
                        let set = columns
                            .split(',')
                            .map(|column| format!("{column} = NULL"))
                            .collect::<Vec<_>>()
                            .join(", ");
                        // The host/child auto-touch TEMP triggers stamp `updated_at` and re-index every
                        // detached referrer.
                        connection.execute(
                            &format!("UPDATE {table} SET {set} WHERE {first} = ?1"),
                            [id_bytes],
                        )?;
                    }
                }
                // These referrers were scheduled above and have now been purged before this row.
                PurgeRule::Purge => {}
                PurgeRule::Home => {
                    // Whatever is still homed here: in the trash with a holder that is in it, so it
                    // goes; or, of a holder with no trash, it goes only if it needs a home.
                    let detached =
                        ids(connection, "SELECT id FROM entity WHERE parent_id = ?1", id)?;
                    connection.execute(
                    "UPDATE entity SET parent_id = NULL, parent_kind = NULL WHERE parent_id = ?1",
                    [id_bytes],
                )?;
                    for row in &detached {
                        ctx.touch(row)?;
                    }
                }
                PurgeRule::Drop => {
                    // A line left with other parts must still sum: Money says what becomes of them.
                    if *table == "txn_split" {
                        crate::commands::txn::refile_parts_of(ctx, id)?;
                    }
                    connection.execute(
                        &format!("DELETE FROM {table} WHERE {first} = ?1"),
                        [id_bytes],
                    )?;
                }
                // WHAT AN ORIGIN FILLS IS THE TARGET OF ITS FOLLOW, for whatever kind it is (an
                // account, a calendar, a folder): the follow stops with it, as `follow.stop` stops
                // one. The sources it kept are forgotten (the rows they named stay the member's own,
                // or are already gone with the target and leave only their tombstones), and the
                // origin goes.
                PurgeRule::Forget => {
                    connection.execute(
                    "DELETE FROM source WHERE origin_id IN (SELECT id FROM origin WHERE fills = ?1)",
                    [id_bytes],
                )?;
                    connection.execute("DELETE FROM origin WHERE fills = ?1", [id_bytes])?;
                }
                PurgeRule::Refuse => {}
            }
        }
        // A guest that is only this person has nothing left to be but a row with no address and no
        // person, which the table refuses: those go before the person does, the others let go.
        if found.kind == Kind::Person {
            for event in ids(
                connection,
                "SELECT DISTINCT event_id FROM event_guest WHERE person_id = ?1 AND address IS NULL",
                id,
            )? {
                let event_bytes = crate::id::parse_id_bytes(&event)?;
                connection.execute(
                "DELETE FROM event_guest WHERE event_id = ?1 AND person_id = ?2 AND address IS NULL",
                [event_bytes, id_bytes],
            )?;
                ctx.touch(&event)?;
            }
        }
        // Album covers reference `photo(id)` with `ON DELETE SET NULL`, so purging one copy
        // clears only albums whose cover is that exact photograph, leaving duplicate-byte photos intact.
        // The people and things a note was about lose its words from their search
        // text; they are not touched, only re-indexed.
        for target in ids(
            connection,
            "SELECT to_id FROM edge WHERE from_id = ?1 AND rel = 'about'",
            id,
        )? {
            ctx.mark_for_index(&target);
        }
        // What the purged entity labelled (a tag on things, a list or album that
        // held them, a relation between people) loses its title from their text;
        // the edges go with the entity, so they are named before it goes.
        for labelled in ids(
            connection,
            "SELECT from_id FROM edge WHERE to_id = ?1 AND rel = 'tagged'
         UNION SELECT to_id FROM edge WHERE from_id = ?1 AND rel = 'contains'
         UNION SELECT from_id FROM edge WHERE label_id = ?1
         UNION SELECT to_id FROM edge WHERE label_id = ?1",
            id,
        )? {
            ctx.mark_for_index(&labelled);
        }
        // The index forgets the entity FIRST: a purge names the words the entity holds
        // now (`index::purge`), and a Locker item's plain text is its sidecars' rows.
        crate::index::purge(connection, id)?;
        // A Locker item's sidecars are deleted explicitly, in this commit, though
        // they declare ON DELETE CASCADE. A cascade would fire the same `AFTER DELETE` triggers (the
        // commit's touch triggers and the history's rely on that for every other child); the explicit
        // deletes only keep the order plain: sidecars, then the item row, then the entity.
        if found.kind == Kind::LockerItem {
            for table in ["locker_item_field", "locker_item_passkey"] {
                connection.execute(
                    &format!("DELETE FROM {table} WHERE item_id = ?1"),
                    [id_bytes],
                )?;
            }
            connection.execute("DELETE FROM locker_item WHERE id = ?1", [id_bytes])?;
        }
        crate::commands::mention::unlink_purged(ctx, &id_bytes)?;
        connection.execute("DELETE FROM entity WHERE id = ?1", [id_bytes])?;
        purged.push(id.to_owned());
    }
    Ok(())
}

const BY_IDS: &str = r#"{
  "type": "object",
  "anyOf": [{ "required": ["id"] }, { "required": ["ids"] }],
  "additionalProperties": false,
  "properties": {
    "id": { "type": "string", "minLength": 1 },
    "ids": { "type": "array", "minItems": 1, "maxItems": 500,
             "items": { "type": "string", "minLength": 1 } }
  }
}"#;

const BY_ID: &str = r#"{
  "type": "object",
  "required": ["id"],
  "additionalProperties": false,
  "properties": { "id": { "type": "string", "minLength": 1 } }
}"#;

/// The kinds a member picks by name, so two of one name in one place could not be told apart.
/// A category has its own rule, by its group.
const fn is_told_by_name(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Place
            | Kind::List
            | Kind::TaskList
            | Kind::TaskFilter
            | Kind::Notebook
            | Kind::WorkoutKind
            | Kind::TouchKind
            | Kind::Relation
    )
}

/// The refusal when another live item of `kind` in the same home is called `title`, whatever its
/// case. Omit the parent to check the existing home. An explicit null checks the root.
///
/// # Errors
/// SQLite's refusal.
pub(crate) fn name_refusal(
    connection: &Connection,
    kind: Kind,
    title: &str,
    own: Option<&str>,
    parent: Option<Option<&str>>,
) -> Result<Option<String>> {
    if !is_told_by_name(kind) {
        return Ok(None);
    }
    let own = crate::id::parse_opt_id_bytes(own)?;
    let destination = crate::id::parse_opt_id_bytes(parent.flatten())?;
    let other: Option<String> = connection
        .query_row(
            "SELECT title FROM entity INDEXED BY entity_by_title_nocase
              WHERE kind = ?1 AND title = ?2 COLLATE NOCASE AND deleted_at IS NULL
                AND id IS NOT ?3
                AND parent_id IS CASE WHEN ?4 THEN ?5 ELSE (SELECT parent_id FROM entity WHERE id = ?3) END
              LIMIT 1",
            rusqlite::params![kind.as_str(), title.trim(), own, parent.is_some(), destination],
            |row| row.get(0),
        )
        .optional()?;
    Ok(other.map(|title| format!("“{title}” already exists.")))
}

fn pre_retitle(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let found = match lookup_live(ctx.connection(), ctx.required_str("id")?)? {
        Ok(found) => found,
        Err(sentence) => return Ok(Some(sentence)),
    };
    let title = if found.kind == Kind::Category {
        crate::commands::money::category_retitle_title(ctx.required_str("title")?)
    } else {
        ctx.required_str("title")?.trim().to_owned()
    };
    let may_be_named = found.kind.spec().may_be_named;
    if !may_be_named && !title.is_empty() {
        return Ok(Some(format!("a {} has no name", found.kind.noun())));
    }
    // A photograph may have no title at all; nothing else that is named may.
    if may_be_named && found.kind != Kind::Photo && title.is_empty() {
        let mut noun = found.kind.noun();
        if noun == "thread" {
            "chat".clone_into(&mut noun);
        }
        return Ok(Some(format!("Enter a name for the {noun}.")));
    }
    if found.kind == Kind::Category
        && let Some(sentence) =
            crate::commands::money::category_retitle_refusal(ctx.connection(), &found.id, &title)?
    {
        return Ok(Some(sentence));
    }
    if found.kind == Kind::Tag
        && let Some(other) =
            crate::commands::tag::find_concept(ctx.connection(), Kind::Tag, &title)?
        && other != found.id
    {
        return Ok(Some(format!("“{title}” already exists.")));
    }
    name_refusal(ctx.connection(), found.kind, &title, Some(&found.id), None)
}

#[derive(serde::Deserialize)]
struct RetitleInput {
    id: String,
    title: String,
}

#[derive(serde::Deserialize)]
struct ByIdInput {
    id: String,
}

/// THE ONE PATH THAT RENAMES A ROW: a kind's own edit command that takes a title calls this, so
/// the mentions waiting for the new title resolve ([`crate::commands::mention::resolve_waiting`]).
/// Returns whether the title changed.
pub(crate) fn rename(ctx: &CommandCtx<'_, '_>, id: &str, title: &str) -> Result<bool> {
    let id_bytes = crate::id::parse_id_bytes(id)?;
    let was: Option<String> = ctx
        .connection()
        .query_row(
            "SELECT title FROM entity WHERE id = ?1 AND kind = 'tag'",
            [id_bytes],
            |row| row.get(0),
        )
        .optional()?;
    let changed = ctx.connection().execute(
        "UPDATE entity SET title = ?2 WHERE id = ?1 AND title <> ?2",
        rusqlite::params![id_bytes, title],
    )?;
    if changed > 0 {
        let kind: Option<String> = ctx
            .connection()
            .query_row("SELECT kind FROM entity WHERE id = ?1", [id_bytes], |row| {
                row.get(0)
            })
            .optional()?;
        if kind.as_deref() == Some(Kind::Category.as_str()) {
            crate::commands::money::retitle_category_keys(ctx.connection(), id, title)?;
        }
        if kind.as_deref() == Some(Kind::Note.as_str()) {
            crate::commands::note::sync_sort_title(ctx.connection(), id)?;
        }
        if let Some(was) = was {
            ctx.connection().execute(
                "UPDATE grouping SET key = ?2 WHERE id = ?1",
                rusqlite::params![id_bytes, crate::model::fold_label(title)],
            )?;
            crate::commands::note::retag_notes(ctx, id, &was, Some(title))?;
        }
        crate::commands::mention::resolve_waiting(ctx, id)?;
        let note: bool = ctx.connection().query_row(
            "SELECT EXISTS (SELECT 1 FROM note WHERE id = ?1 AND teaching_starter = 1)",
            [id_bytes],
            |row| row.get(0),
        )?;
        if note {
            crate::commands::note::clear_teaching_starter(ctx, id)?;
        }
    }
    Ok(changed > 0)
}

fn retitle(ctx: &CommandCtx<'_, '_>) -> Result<serde_json::Value> {
    let input: RetitleInput = ctx.parse_input()?;
    let kind = find(ctx.connection(), &input.id)?.map(|found| found.kind);
    let title = if kind == Some(Kind::Category) {
        crate::commands::money::category_retitle_title(&input.title)
    } else {
        input.title.trim().to_owned()
    };
    rename(ctx, &input.id, &title)?;
    with_rev(
        ctx,
        &input.id,
        serde_json::json!({ "id": input.id, "title": title }),
    )
}

fn pre_trash(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let found = match lookup_live(ctx.connection(), ctx.required_str("id")?)? {
        Ok(found) => found,
        Err(sentence) => return Ok(Some(sentence)),
    };
    if let Some(sentence) = protected(ctx.connection(), &found)? {
        return Ok(Some(sentence));
    }
    Ok((!found.kind.has_trash())
        .then(|| format!("a {} is deleted, not moved to the trash", found.kind.noun())))
}

fn pre_trash_each(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    ctx.check_each(pre_trash)
}

fn trash(ctx: &CommandCtx<'_, '_>) -> Result<serde_json::Value> {
    let stamp = trash_stamp(ctx)?;
    let mut trashed = Vec::new();
    for id in ctx.target_ids() {
        // A row an earlier one of the same list already took with it keeps its holder's name.
        if find(ctx.connection(), &id)?.is_some_and(|found| found.deleted_at.is_none()) {
            trash_one(ctx, &id, &stamp, &mut trashed)?;
        }
    }
    Ok(serde_json::json!({ "trashed": trashed, "purge_at": crate::clock::format_iso_ms(stamp.1) }))
}

fn pre_restore(ctx: &CommandCtx<'_, '_>, batch: &[String]) -> Result<Option<String>> {
    let found = match lookup(ctx.connection(), ctx.required_str("id")?)? {
        Ok(found) => found,
        Err(sentence) => return Ok(Some(sentence)),
    };
    if found.deleted_at.is_none() {
        return Ok(Some(format!("“{}” isn’t in Trash.", found.title)));
    }
    // ONE ITEM COMES OUT OF A TRASHED HOLDER ("I trashed the folder but need this file"): at the
    // top level, where its kind may sit. A kind that needs a home (an event, a section) is not
    // brought back into a trashed one: the holder comes back first.
    // A photograph or document captured inside an item comes back only with the item: alone it
    // would land in the library, where it never was.
    if let Some((home, title)) = trashed_home(ctx.connection(), &found.id)?
        && !found.kind.spec().may_be_top
        && !batch.contains(&home)
    {
        return Ok(Some(format!("Restore “{title}” from Trash first.")));
    }
    if let Some((host, title)) = trashed_capture_host(ctx.connection(), &found)?
        && !batch.contains(&host)
    {
        return Ok(Some(format!("Restore “{title}” from Trash first.")));
    }
    // THE GRACE WINDOW REFUSES NOTHING. An overdue row is emptied by the pass
    // at launch (`Vault::empty_overdue_trash`); until that pass runs it is a
    // trashed row like any other, and a member who got there first gets it back.
    Ok(None)
}

/// A hidden capture's host, id and title, when the host is in the trash.
fn trashed_capture_host(
    connection: &Connection,
    found: &Found,
) -> Result<Option<(String, String)>> {
    if !matches!(found.kind, Kind::Photo | Kind::Document) {
        return Ok(None);
    }
    let id_bytes = crate::id::parse_id_bytes(&found.id)?;
    Ok(connection
        .query_row(
            "SELECT h.id, h.title FROM entity e JOIN entity h ON h.id = e.parent_id
              WHERE e.id = ?1 AND e.parent_kind <> 'folder' AND h.deleted_at IS NOT NULL",
            [id_bytes],
            |row| Ok((crate::id::get_id(row, 0)?, row.get(1)?)),
        )
        .optional()?)
}

/// This row's home, id and title, when the home is in the trash.
fn trashed_home(connection: &Connection, id: &str) -> Result<Option<(String, String)>> {
    let id_bytes = crate::id::parse_id_bytes(id)?;
    Ok(connection
        .query_row(
            "SELECT h.id, h.title FROM entity e JOIN entity h ON h.id = e.parent_id
              WHERE e.id = ?1 AND h.deleted_at IS NOT NULL",
            [id_bytes],
            |row| Ok((crate::id::get_id(row, 0)?, row.get(1)?)),
        )
        .optional()?)
}

/// Bring one entity back from the trash, and what its trash took with it: the rows that name it
/// in `trashed_by`, and the rows that name those. A row trashed on its own names no one and stays.
pub(crate) fn restore_one(ctx: &CommandCtx<'_, '_>, id: &str) -> Result<Vec<String>> {
    let mut restored = Vec::new();
    // Out of a trashed home it comes back at the top level; a live home is where it returns to.
    if trashed_home(ctx.connection(), id)?.is_some() {
        let id_bytes = crate::id::parse_id_bytes(id)?;
        ctx.connection().execute(
            "UPDATE entity SET parent_id = NULL, parent_kind = NULL WHERE id = ?1",
            [id_bytes],
        )?;
    }
    restore_row(ctx, id, &mut restored)?;
    for restored_id in &restored {
        if find(ctx.connection(), restored_id)?.is_some_and(|found| found.kind == Kind::Touch) {
            crate::commands::touch::refresh_last_touch_for_touch(ctx.connection(), restored_id)?;
        }
    }
    Ok(restored)
}

fn restore_row(ctx: &CommandCtx<'_, '_>, id: &str, restored: &mut Vec<String>) -> Result<()> {
    // The rows naming it are read first: clearing `id` does not change them, but the order is
    // the one a reader expects (the holder, then what it held).
    let with_it = ids(
        ctx.connection(),
        "SELECT id FROM entity WHERE trashed_by = ?1 ORDER BY n",
        id,
    )?;
    let id_bytes = crate::id::parse_id_bytes(id)?;
    ctx.connection().execute(
        "UPDATE entity SET deleted_at = NULL, purge_at = NULL, trashed_by = NULL WHERE id = ?1",
        [id_bytes],
    )?;
    crate::commands::mention::resolve_waiting(ctx, id)?;
    restored.push(id.to_owned());
    for member in with_it {
        restore_row(ctx, &member, restored)?;
    }
    Ok(())
}

/// `entity.restore`.
fn restore(ctx: &CommandCtx<'_, '_>) -> Result<serde_json::Value> {
    let mut restored = Vec::new();
    let ordered = crate::commands::history::holders_first(ctx, ctx.target_ids(), String::as_str)?;
    for id in ordered {
        if find(ctx.connection(), &id)?.is_some_and(|found| found.deleted_at.is_some()) {
            restored.extend(restore_one(ctx, &id)?);
        }
    }
    Ok(serde_json::json!({ "restored": restored }))
}

fn pre_restore_each(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let batch = ctx.target_ids();
    for id in &batch {
        if let Some(sentence) = pre_restore(&ctx.for_target(id), &batch)? {
            return Ok(Some(sentence));
        }
    }
    Ok(None)
}

fn pre_purge(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let found = match lookup(ctx.connection(), ctx.required_str("id")?)? {
        Ok(found) => found,
        Err(sentence) => return Ok(Some(sentence)),
    };
    if let Some(sentence) = protected(ctx.connection(), &found)? {
        return Ok(Some(sentence));
    }
    if found.kind.has_trash() && found.deleted_at.is_none() {
        return Ok(Some(format!("Move “{}” to Trash first.", found.title)));
    }
    purge_refusal(ctx.connection(), &found, None, None)
}

fn purge(ctx: &CommandCtx<'_, '_>) -> Result<serde_json::Value> {
    let input: ByIdInput = ctx.parse_input()?;
    let touch_people = if find(ctx.connection(), &input.id)?.is_some_and(|f| f.kind == Kind::Touch)
    {
        crate::commands::touch::people_of_touch(ctx.connection(), &input.id)?
    } else {
        Vec::new()
    };
    let mut purged = Vec::new();
    purge_one(ctx, &input.id, &mut purged)?;
    for person_id in touch_people {
        crate::commands::touch::refresh_last_touch(ctx.connection(), &person_id)?;
    }
    // What nothing names any more is released with it: its bytes, and a
    // thumbnail only it had.
    let released = crate::blob::collect(ctx.connection())?;
    // And what it said leaves the search index's pages, not only its rows.
    Ok(serde_json::json!({ "purged": purged, "released": released }))
}

fn pre_empty(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let kinds = match (
        ctx.input.get("kinds"),
        ctx.optional_str("kind"),
        ctx.optional_str("with_kind"),
    ) {
        (Some(_), Some(_), _) | (Some(_), _, Some(_)) => {
            return Ok(Some(
                "Name kinds together, or use `kind` and `with_kind`, not both.".to_owned(),
            ));
        }
        (Some(value), None, None) => {
            let Some(kinds) = value.as_array() else {
                return Ok(Some("`kinds` must be a list of kinds.".to_owned()));
            };
            if kinds.is_empty() {
                return Ok(Some("Name at least one kind of trash to empty.".to_owned()));
            }
            if kinds.len() > Kind::ALL.len() {
                return Ok(Some("That list names too many kinds of trash.".to_owned()));
            }
            let mut seen = std::collections::BTreeSet::new();
            let mut result = Vec::with_capacity(kinds.len());
            for value in kinds {
                let Some(word) = value.as_str() else {
                    return Ok(Some("Each kind in `kinds` must be a string.".to_owned()));
                };
                if !seen.insert(word) {
                    return Ok(Some(format!("`{word}` is named more than once.")));
                }
                result.push(word.to_owned());
            }
            result
        }
        (None, kind, with_kind) => kind
            .into_iter()
            .chain(with_kind)
            .map(str::to_owned)
            .collect(),
    };
    for word in &kinds {
        match Kind::parse(word) {
            None => {
                return Ok(Some(format!(
                    "`{word}` is not a kind of thing in this vault"
                )));
            }
            Some(kind) if !kind.has_trash() => {
                return Ok(Some(format!("a {} has no trash to empty", kind.noun())));
            }
            Some(_) => {}
        }
    }
    if ctx.input.get("kinds").is_none()
        && ctx.optional_str("with_kind").is_some()
        && ctx.optional_str("kind").is_none()
    {
        return Ok(Some(
            "`with_kind` names a second kind beside `kind`, which is absent".to_owned(),
        ));
    }
    Ok(None)
}

/// How many trashed rows one read of the pass takes.
const DOOMED_CHUNK: i64 = 64;

#[derive(serde::Deserialize)]
struct EmptyTrashInput {
    kinds: Option<Vec<String>>,
    kind: Option<String>,
    with_kind: Option<String>,
    due_only: Option<bool>,
    limit: Option<u64>,
    defer_collect: Option<bool>,
    after: Option<String>,
}

fn parse_empty_trash_cursor(after: Option<&str>) -> Result<Option<(i64, i64, bool)>> {
    let Some(after) = after.filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    let mut fields = after.split('\u{1f}');
    let (Some(raw_at), Some(raw_n), Some(raw_deferred)) =
        (fields.next(), fields.next(), fields.next())
    else {
        return Err(VaultError::InvalidInput {
            name: "after".to_owned(),
            detail: "the trash cursor is not valid".to_owned(),
        });
    };
    let at = raw_at
        .parse::<i64>()
        .ok()
        .filter(|at| *at >= 0)
        .ok_or_else(|| VaultError::InvalidInput {
            name: "after".to_owned(),
            detail: "the trash cursor is not valid".to_owned(),
        })?;
    let n = raw_n
        .parse::<i64>()
        .ok()
        .filter(|n| *n >= 0)
        .ok_or_else(|| VaultError::InvalidInput {
            name: "after".to_owned(),
            detail: "the trash cursor is not valid".to_owned(),
        })?;
    let deferred = match raw_deferred {
        "0" => false,
        "1" => true,
        _ => {
            return Err(VaultError::InvalidInput {
                name: "after".to_owned(),
                detail: "the trash cursor is not valid".to_owned(),
            });
        }
    };
    if fields.next().is_some() {
        return Err(VaultError::InvalidInput {
            name: "after".to_owned(),
            detail: "the trash cursor is not valid".to_owned(),
        });
    }
    Ok(Some((at, n, deferred)))
}

fn empty_trash_cursor(at: i64, n: i64, deferred: bool) -> String {
    format!("{at}\u{1f}{n}\u{1f}{}", u8::from(deferred))
}

// A capture trashed with its owner belongs to that owner's Trash. An independently
// trashed file can also go with its owner, because a purge removes everything still homed there.
macro_rules! in_trash_scope {
    ($kinds:literal) => {
        concat!(
            "((e.kind IN (", $kinds, ") AND (e.trashed_by IS NULL OR e.kind NOT IN ('document', 'photo') OR e.parent_kind = 'folder')) \
              OR (e.kind IN ('document', 'photo') AND e.parent_kind IN (", $kinds, ") \
                  AND EXISTS (SELECT 1 FROM entity h WHERE h.id = e.parent_id AND h.deleted_at IS NOT NULL)))"
        )
    };
}

pub const TRASH_COUNT_SQL: &str = concat!(
    "SELECT coalesce(sum(1 + CASE WHEN e.kind = 'person' THEN \
         (SELECT count(*) FROM reading r WHERE r.person_id = e.id) ELSE 0 END), 0) AS count \
     FROM entity e INDEXED BY entity_trashed WHERE e.deleted_at IS NOT NULL AND ",
    in_trash_scope!(":first, :second, :third")
);

fn trash_candidates(
    connection: &Connection,
    due_by: Option<i64>,
    kinds: &[String],
    after: Option<(i64, i64, bool)>,
    limit: i64,
) -> Result<Vec<(String, i64, i64)>> {
    use rusqlite::types::Value;

    let mut binds = Vec::new();
    // Use the expiry index for launch cleanup so a single overdue item never
    // costs a walk of everything still inside the recovery window.
    let (time, eligible) = if let Some(now) = due_by {
        binds.push(Value::Integer(now));
        ("e.purge_at", "e.purge_at <= ?")
    } else {
        ("e.deleted_at", "e.deleted_at IS NOT NULL")
    };
    let mut select = format!("SELECT e.id, {time}, e.n FROM entity e WHERE {eligible}");
    if !kinds.is_empty() {
        let marks = (1..=kinds.len())
            .map(|i| format!("?{}", binds.len() + i))
            .collect::<Vec<_>>()
            .join(",");
        select.push_str(" AND ");
        select.push_str(&format!(in_trash_scope!("{marks}"), marks = marks));
        binds.extend(kinds.iter().cloned().map(Value::Text));
    }
    let read = |seek: &str, cursor: &[i64], take: i64| -> Result<Vec<_>> {
        let sql = format!("{select} {seek} ORDER BY {time}, e.n LIMIT ?");
        let params = binds
            .iter()
            .cloned()
            .chain(cursor.iter().copied().map(Value::Integer))
            .chain([Value::Integer(take)]);
        Ok(connection
            .prepare(&sql)?
            .query_map(rusqlite::params_from_iter(params), |row| {
                Ok((crate::id::get_id(row, 0)?, row.get(1)?, row.get(2)?))
            })?
            .collect::<rusqlite::Result<_>>()?)
    };
    let Some((at, n, _)) = after else {
        return read("", &[], limit);
    };
    // SQLite can seek a row-value comparison by timestamp alone. Split the
    // tie from the next range to avoid revisiting the whole timestamp.
    let mut rows = read(&format!("AND {time} = ? AND e.n > ?"), &[at, n], limit)?;
    let remaining = limit - rows.len() as i64;
    if remaining > 0 {
        rows.extend(read(&format!("AND {time} > ?"), &[at], remaining)?);
    }
    Ok(rows)
}

/// Purge what is in the trash: one kind's (with `with_kind`, a second beside it: a People trash holds people and lists), or every kind's; all of it, or only
/// what has waited out its window; and, with a `limit`, at most that many
/// entity rows, children before their holders, saying `more` when
/// something else is due. A target refused by its kind's purge rule (such as the owner's person,
/// the default calendar, or an activity kind that still has live uses) stays in the trash and does
/// not stop the rest. With
/// `defer_collect` the bytes nothing names any more are not collected here: the caller of a
/// pass in batches collects once at its end.
fn empty_trash(ctx: &CommandCtx<'_, '_>) -> Result<serde_json::Value> {
    let input: EmptyTrashInput = ctx.parse_input()?;
    let due_only = input.due_only.unwrap_or(false);
    let limit = input.limit.and_then(|limit| usize::try_from(limit).ok());
    let defer_collect = input.defer_collect.unwrap_or(false);
    let mut after = parse_empty_trash_cursor(input.after.as_deref())?;
    if input.after.is_some() && limit.is_none() {
        return Err(VaultError::InvalidInput {
            name: "after".to_owned(),
            detail: "a trash cursor requires a limited pass".to_owned(),
        });
    }
    // A pass that empties only what is overdue trusts the clock only within bounds of the vault's
    // last commit (#1191, V19): otherwise nothing is overdue.
    if due_only && !crate::clock::is_credible(ctx.connection(), ctx.now_ms)? {
        return Ok(serde_json::json!({ "purged": 0, "released": [], "more": false }));
    }
    let kinds = input
        .kinds
        .unwrap_or_else(|| input.kind.into_iter().chain(input.with_kind).collect());
    let mut purged = Vec::new();
    let mut more = false;
    let mut deferred = after.as_ref().is_some_and(|(_, _, deferred)| *deferred);
    let mut next_cursor = None;
    let paged = limit.is_some();
    'pass: loop {
        let mut chunk = trash_candidates(
            ctx.connection(),
            due_only.then_some(ctx.now_ms),
            &kinds,
            after,
            DOOMED_CHUNK + i64::from(paged),
        )?;
        let page_has_more = chunk.len() > DOOMED_CHUNK as usize;
        chunk.truncate(DOOMED_CHUNK as usize);
        if chunk.is_empty() {
            if deferred {
                more = true;
                next_cursor = Some(String::new());
            }
            break;
        }
        let mut page_cursor = after;
        for (id, order_at, n) in &chunk {
            // Gone already: it went with a holder purged earlier in this pass.
            let Some(found) = find(ctx.connection(), id)? else {
                page_cursor = Some((*order_at, *n, deferred));
                continue;
            };
            if limit.is_some_and(|limit| purged.len() >= limit) {
                more = true;
                next_cursor = page_cursor
                    .as_ref()
                    .map(|(at, n, deferred)| empty_trash_cursor(*at, *n, *deferred))
                    .or_else(|| Some(String::new()));
                break 'pass;
            }
            page_cursor = Some((*order_at, *n, deferred));
            let remaining = limit.map(|n| n.saturating_sub(purged.len()));
            if purge_refusal(
                ctx.connection(),
                &found,
                due_only.then_some(ctx.now_ms),
                remaining,
            )?
            .is_some()
            {
                continue;
            }
            // A limited pass stops closure traversal after the remaining row budget. Oversized
            // ancestors stay in the trash while the keyset scan advances through their due
            // descendants, each of which can later fit on its own. This bounds both rows and
            // candidate visits per call without losing progress on deep trees.
            if let Some(remaining) = remaining
                && !purge_closure_fits(ctx.connection(), id, remaining)?
            {
                deferred = true;
                page_cursor = Some((*order_at, *n, true));
                if found.kind == Kind::Person && remaining > 0 {
                    // A due Person authorizes purging all of its reading rows. Remove only
                    // the bounded FK-index prefix now; the Person remains due for a later
                    // pass, which starts at the new first child.
                    purge_person_reading_prefix(ctx, id, remaining, &mut purged)?;
                }
                continue;
            }
            purge_one(ctx, id, &mut purged)?;
        }
        if paged {
            if page_has_more {
                more = true;
                next_cursor = page_cursor
                    .as_ref()
                    .map(|(at, n, deferred)| empty_trash_cursor(*at, *n, *deferred));
            } else if deferred {
                more = true;
                next_cursor = Some(String::new());
            }
            break;
        }
        let Some((_, last_at, last_n)) = chunk.last() else {
            break;
        };
        after = Some((*last_at, *last_n, false));
    }
    // A pass in batches collects once at its end (`defer_collect`): collecting is one walk of
    // every blob, and a batch that paid it each time paid the whole library for a handful of rows.
    let released = if defer_collect {
        if due_only && !purged.is_empty() {
            crate::tidy::defer_collection(ctx.vault_path())?;
        }
        Vec::new()
    } else {
        crate::blob::collect(ctx.connection())?
    };
    Ok(serde_json::json!({
        "purged": purged.len(),
        "released": released,
        "more": more,
        "next": next_cursor
    }))
}

#[must_use]
pub fn definitions() -> Vec<CommandDefinition> {
    vec![
        CommandDefinition::plain(
            "entity.retitle",
            "entity",
            r#"{
              "type": "object",
              "required": ["id", "title"],
              "additionalProperties": false,
              "properties": {
                "id": { "type": "string", "minLength": 1 },
                "title": { "type": "string", "maxLength": 1000 },
                "expected_rev": { "type": "integer", "minimum": 0 }
              }
            }"#,
            Idempotency::Idempotent,
            &[
                STALE_GUARD[0],
                STALE_GUARD[1],
                CommandCondition {
                    predicate: "title_is_changeable",
                    check: pre_retitle,
                },
            ],
            retitle,
        ),
        CommandDefinition::plain(
            "entity.move",
            "entity",
            r#"{
              "type": "object",
              "anyOf": [{ "required": ["id"] }, { "required": ["ids"] }],
              "additionalProperties": false,
              "properties": {
                "id": { "type": "string", "minLength": 1 },
                "ids": { "type": "array", "minItems": 1, "maxItems": 500,
                         "items": { "type": "string", "minLength": 1 } },
                "parent_id": { "type": ["string", "null"] }
              }
            }"#,
            Idempotency::Idempotent,
            &[CommandCondition {
                predicate: "entity_can_go_there",
                check: pre_move_each,
            }],
            move_entity,
        ),
        CommandDefinition::plain(
            "entity.trash",
            "entity",
            BY_IDS,
            Idempotency::Once,
            &[CommandCondition {
                predicate: "entity_can_be_trashed",
                check: pre_trash_each,
            }],
            trash,
        ),
        CommandDefinition::plain(
            "entity.restore",
            "entity",
            BY_IDS,
            Idempotency::Once,
            &[CommandCondition {
                predicate: "entity_is_in_the_trash",
                check: pre_restore_each,
            }],
            restore,
        ),
        permanent(CommandDefinition::plain(
            "entity.purge",
            "entity",
            BY_ID,
            Idempotency::Once,
            &[CommandCondition {
                predicate: "entity_can_be_purged",
                check: pre_purge,
            }],
            purge,
        )),
        permanent(CommandDefinition::plain(
            "entity.empty_trash",
            "entity",
            r#"{
              "type": "object",
              "additionalProperties": false,
              "properties": {
                "kind": { "type": "string", "minLength": 1 },
                "with_kind": { "type": "string", "minLength": 1 },
                "due_only": { "type": "boolean" },
                "limit": { "type": "integer", "minimum": 1 },
                "kinds": { "type": "array", "minItems": 1, "maxItems": 25, "uniqueItems": true,
                  "items": { "type": "string", "minLength": 1 } },
                "defer_collect": { "type": "boolean" },
                "after": { "type": "string", "maxLength": 128 }
              }
            }"#,
            Idempotency::Idempotent,
            &[CommandCondition {
                predicate: "kind_has_a_trash",
                check: pre_empty,
            }],
            empty_trash,
        )),
    ]
}

/// A permanent delete is presented the same for every kind: medium risk, and
/// parked for the owner's confirmation on every non-owner-device invocation
/// (#306 d2). It is what Locker's own purge carried; it is now the one level
/// for `entity.purge` and `entity.empty_trash` whatever they remove.
pub(crate) fn permanent(mut definition: CommandDefinition) -> CommandDefinition {
    definition.risk = Risk::Medium;
    definition.confirm = true;
    definition
}

#[cfg(test)]
mod purge_bound_tests {
    use super::DOOMED_CHUNK;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    use rusqlite::trace::{TraceEvent, TraceEventCodes};
    use serde_json::json;

    use crate::commands::{Command, CommandStatus, Registry};
    use crate::model::Kind;
    use crate::{FixedClock, Principal, SeededIds, Vault};

    fn world() -> (tempfile::TempDir, Vault, Registry, Principal) {
        let directory = tempfile::tempdir().expect("temporary vault directory");
        let vault = Vault::create_with(
            directory.path().join("vault.db"),
            Box::new(FixedClock::frozen()),
            Box::new(SeededIds::new("purge-bound")),
        )
        .expect("found a test vault");
        vault.found("Purge", "Ada").expect("founded owner");
        let registry = Registry::with_system_commands().expect("system command registry");
        (directory, vault, registry, Principal::owner("test"))
    }

    fn account_with_lines(vault: &Vault, count: usize) -> String {
        let account = vault.ids().next();
        let account_bytes = crate::id::parse_id_bytes(&account).expect("account bytes");
        let lines: Vec<_> = (0..count).map(|_| vault.ids().next()).collect();
        let now = vault.clock().now_text();
        vault
            .commit(|tx| {
                tx.insert_entity(&account, Kind::Account, "Statement", &now)?;
                tx.connection().execute(
                    "INSERT INTO account (id, type, currency) VALUES (?1, 'checking', 'USD')",
                    [account_bytes],
                )?;
                for id in &lines {
                    let id_bytes = crate::id::parse_id_bytes(id)?;
                    tx.insert_entity(id, Kind::Transaction, "Line", &now)?;
                    tx.connection().execute(
                        "INSERT INTO txn (id, account_id, posted_on, amount_minor, entered)
                         VALUES (?1, ?2, '2026-03-01', -1, 'statement')",
                        rusqlite::params![id_bytes, account_bytes],
                    )?;
                }
                Ok(())
            })
            .expect("seeded the account and lines");
        account
    }

    fn execute(
        vault: &Vault,
        registry: &Registry,
        principal: &Principal,
        name: &str,
        input: serde_json::Value,
    ) -> serde_json::Value {
        let outcome = vault
            .execute(registry, principal, &Command::new(name, input))
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_eq!(
            outcome.status,
            CommandStatus::Executed,
            "{name}: {outcome:?}"
        );
        outcome.output
    }

    fn count_statements<T>(vault: &Vault, action: impl FnOnce() -> T) -> (T, usize) {
        let statements = Arc::new(AtomicUsize::new(0));
        let seen = Arc::clone(&statements);
        vault
            .with_exclusive_connection(|connection| {
                connection.trace_v2(
                    TraceEventCodes::SQLITE_TRACE_STMT,
                    Some(move |event: TraceEvent<'_>| {
                        if matches!(event, TraceEvent::Stmt(_, _)) {
                            seen.fetch_add(1, Ordering::Relaxed);
                        }
                    }),
                )
            })
            .expect("installed SQLite statement trace");
        let result = action();
        vault
            .with_exclusive_connection(|connection| {
                connection.trace_v2(TraceEventCodes::empty(), None::<fn(TraceEvent<'_>)>)
            })
            .expect("removed SQLite statement trace");
        (result, statements.load(Ordering::Relaxed))
    }

    fn count_vm_steps<T>(vault: &Vault, action: impl FnOnce() -> T) -> (T, usize) {
        let steps = Arc::new(AtomicUsize::new(0));
        let seen = Arc::clone(&steps);
        vault
            .with_exclusive_connection(|connection| {
                connection.progress_handler(
                    100,
                    Some(move || {
                        seen.fetch_add(100, Ordering::Relaxed);
                        false
                    }),
                )
            })
            .expect("installed SQLite VM progress handler");
        let result = action();
        vault
            .with_exclusive_connection(|connection| {
                connection.progress_handler(0, None::<fn() -> bool>)
            })
            .expect("removed SQLite VM progress handler");
        (result, steps.load(Ordering::Relaxed))
    }

    fn person_with_readings(vault: &Vault, count: usize) -> String {
        let registry = Registry::with_system_commands().expect("system command registry");
        let person = execute(
            vault,
            &registry,
            &Principal::owner("test"),
            "person.add",
            json!({ "title": "Measured person" }),
        )["id"]
            .as_str()
            .expect("person id")
            .to_owned();
        let person_bytes = crate::id::parse_id_bytes(&person).expect("person bytes");
        let readings: Vec<_> = (0..count).map(|_| vault.ids().next()).collect();
        let now_ms = vault.clock().now_ms();
        let now = crate::clock::format_iso_ms(now_ms);
        vault
            .commit(|tx| {
                for id in &readings {
                    let id_bytes = crate::id::parse_id_bytes(id)?;
                    tx.insert_entity(id, Kind::Reading, "", &now)?;
                    tx.connection().execute(
                        "INSERT INTO reading (id, person_id, metric, at, value)
                         VALUES (?1, ?2, 'weight_kg', 1767225600000, 60.0)",
                        rusqlite::params![id_bytes, person_bytes],
                    )?;
                }
                Ok(())
            })
            .expect("seeded reading rows");
        let due_ms = vault.clock().now_ms();
        vault
            .commit(|tx| {
                tx.connection().execute(
                    "UPDATE entity SET deleted_at = ?2, purge_at = ?2 WHERE id = ?1",
                    rusqlite::params![person_bytes, due_ms],
                )?;
                Ok(())
            })
            .expect("marked person due");
        person
    }

    fn trashed_folder_chain(
        vault: &Vault,
        registry: &Registry,
        principal: &Principal,
        count: usize,
    ) {
        let folders: Vec<_> = (0..count).map(|_| vault.ids().next()).collect();
        let now_ms = vault.clock().now_ms();
        let now = crate::clock::format_iso_ms(now_ms);
        vault
            .commit(|tx| {
                for (index, id) in folders.iter().enumerate() {
                    let parent = index.checked_sub(1).map(|parent| folders[parent].as_str());
                    let id_bytes = crate::id::parse_id_bytes(id)?;
                    tx.insert_entity_in(id, Kind::Folder, "Folder", parent, &now)?;
                    tx.connection().execute(
                        "INSERT INTO grouping (id, kind) VALUES (?1, 'folder')",
                        [id_bytes],
                    )?;
                }
                Ok(())
            })
            .expect("seeded folder chain");
        let root = folders.first().expect("nonempty chain");
        let trash = vault
            .execute(
                registry,
                principal,
                &Command::new("entity.trash", json!({ "id": root })),
            )
            .expect("trashed folder chain");
        assert_eq!(trash.status, CommandStatus::Executed);
        let folders_hex_json = serde_json::to_string(
            &folders
                .iter()
                .map(|id| hex::encode(crate::id::parse_id_bytes(id).expect("folder bytes")))
                .collect::<Vec<_>>(),
        )
        .expect("serialized folder ids");
        vault
            .commit(|tx| {
                tx.connection().execute(
                    "UPDATE entity SET purge_at = ?1
                     WHERE id IN (SELECT unhex(value) FROM json_each(?2))",
                    rusqlite::params![now_ms, folders_hex_json],
                )?;
                Ok(())
            })
            .expect("made folder chain due");
    }

    #[test]
    fn limited_empty_trash_statement_count_is_bounded_for_a_two_thousand_line_holder() {
        let (_directory, vault, registry, principal) = world();
        let account = account_with_lines(&vault, 2_000);
        let account_bytes = crate::id::parse_id_bytes(&account).expect("account bytes");
        execute(
            &vault,
            &registry,
            &principal,
            "entity.trash",
            json!({ "id": account }),
        );

        let (output, statements) = count_statements(&vault, || {
            execute(
                &vault,
                &registry,
                &principal,
                "entity.empty_trash",
                json!({ "limit": 1, "defer_collect": true }),
            )
        });
        assert_eq!(output["purged"], 1);
        assert_eq!(output["more"], true);
        assert!(statements > 0, "the SQLite trace observed the pass");
        assert_eq!(
            vault
                .read(|connection| {
                    Ok(connection.query_row(
                        "SELECT COUNT(*) FROM entity WHERE trashed_by = ?1",
                        [account_bytes],
                        |row| row.get::<_, i64>(0),
                    )?)
                })
                .expect("remaining lines are readable"),
            1_999
        );
    }

    #[test]
    fn limited_empty_trash_statement_count_does_not_grow_with_holder_size() {
        let measure = |line_count| {
            let (_directory, vault, registry, principal) = world();
            let account = account_with_lines(&vault, line_count);
            execute(
                &vault,
                &registry,
                &principal,
                "entity.trash",
                json!({ "id": account }),
            );
            let (output, statements) = count_statements(&vault, || {
                execute(
                    &vault,
                    &registry,
                    &principal,
                    "entity.empty_trash",
                    json!({ "limit": 1, "defer_collect": true }),
                )
            });
            assert_eq!(output["purged"], 1);
            statements
        };

        let two_thousand = measure(2_000);
        let four_thousand = measure(4_000);
        assert_eq!(
            four_thousand, two_thousand,
            "the limit+1 closure preflight runs the same SQL statements for a holder twice as large"
        );
    }

    #[test]
    fn one_overdue_item_skips_the_rest_of_the_recovery_window() {
        let (_directory, vault, registry, principal) = world();
        let account = account_with_lines(&vault, 500);
        execute(
            &vault,
            &registry,
            &principal,
            "entity.trash",
            json!({ "id": account }),
        );
        let due = person_with_readings(&vault, 0);
        let now = vault.clock().now_ms();
        let (rows, steps) = count_vm_steps(&vault, || {
            vault
                .read(|c| super::trash_candidates(c, Some(now), &[], None, DOOMED_CHUNK + 1))
                .expect("overdue items")
        });
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].0, due);
        assert!(
            steps < 500,
            "one expiry visited the rest of the trash: {steps}"
        );
    }

    #[test]
    fn limited_person_purge_vm_work_stays_bounded_at_two_and_four_thousand_readings() {
        let measure = |count| {
            let (_directory, vault, registry, principal) = world();
            person_with_readings(&vault, count);
            let (output, vm_steps) = count_vm_steps(&vault, || {
                execute(
                    &vault,
                    &registry,
                    &principal,
                    "entity.empty_trash",
                    json!({ "limit": 1, "due_only": true, "defer_collect": true }),
                )
            });
            assert_eq!(output["purged"], 1);
            assert_eq!(output["more"], true);
            vm_steps
        };

        let two_thousand = measure(2_000);
        let four_thousand = measure(4_000);
        println!("bounded person purge VM steps: 2k={two_thousand}, 4k={four_thousand}");
        assert!(two_thousand > 0 && four_thousand > 0);
        assert!(
            four_thousand <= two_thousand + 20_000,
            "bounded FK-prefix purge VM work grew with the tail: N={two_thousand}, 2N={four_thousand}"
        );
    }

    #[test]
    fn later_cursor_purge_vm_work_stays_bounded_through_a_deep_folder_chain() {
        let measure = |count| {
            let (_directory, vault, registry, principal) = world();
            trashed_folder_chain(&vault, &registry, &principal, count);
            let first = execute(
                &vault,
                &registry,
                &principal,
                "entity.empty_trash",
                json!({ "limit": 1, "due_only": true, "defer_collect": true }),
            );
            assert_eq!(first["purged"], 0);
            assert_eq!(first["more"], true);
            let mut after = first["next"]
                .as_str()
                .expect("later-page cursor")
                .to_owned();
            assert!(!after.is_empty());

            // Move close to the end of the chain before measuring. With equal trash timestamps,
            // a cursor that seeks only by deleted_at revisits every earlier row on each page.
            let target_pages = count / DOOMED_CHUNK as usize - 1;
            for _ in 1..target_pages {
                let page = execute(
                    &vault,
                    &registry,
                    &principal,
                    "entity.empty_trash",
                    json!({ "limit": 1, "due_only": true, "defer_collect": true, "after": after }),
                );
                assert_eq!(page["purged"], 0);
                assert_eq!(page["more"], true);
                after = page["next"].as_str().expect("next cursor page").to_owned();
                assert!(!after.is_empty());
            }

            let cursor_n = after
                .split('\u{1f}')
                .nth(1)
                .expect("cursor row number")
                .parse::<i64>()
                .expect("numeric cursor row number");
            let (later, vm_steps) = count_vm_steps(&vault, || {
                execute(
                    &vault,
                    &registry,
                    &principal,
                    "entity.empty_trash",
                    json!({ "limit": 1, "due_only": true, "defer_collect": true, "after": after }),
                )
            });
            assert_eq!(later["purged"], 0);
            assert_eq!(later["more"], true);
            let next_cursor = later["next"].as_str().expect("next cursor");
            assert!(!next_cursor.is_empty());
            let next_n = next_cursor
                .split('\u{1f}')
                .nth(1)
                .expect("next cursor row number")
                .parse::<i64>()
                .expect("numeric next cursor row number");
            assert!(next_n > cursor_n, "cursor advances across equal timestamps");
            vm_steps
        };

        let two_hundred = measure(200);
        let four_hundred = measure(400);
        println!("late cursor full-command VM steps: 200={two_hundred}, 400={four_hundred}");
        assert!(two_hundred > 0 && four_hundred > 0);
        assert!(
            four_hundred <= two_hundred + 500,
            "later-page work grew with earlier retained rows: N={two_hundred}, 2N={four_hundred}"
        );
    }

    #[test]
    fn trash_and_purge_statement_counts_scale_linearly_from_n_to_two_n() {
        let measure = |count| {
            let (_directory, vault, registry, principal) = world();
            let account = account_with_lines(&vault, count);
            let (_, trash_statements) = count_statements(&vault, || {
                execute(
                    &vault,
                    &registry,
                    &principal,
                    "entity.trash",
                    json!({ "id": account }),
                )
            });
            let (_, purge_statements) = count_statements(&vault, || {
                execute(
                    &vault,
                    &registry,
                    &principal,
                    "entity.purge",
                    json!({ "id": account }),
                )
            });
            trash_statements + purge_statements
        };
        let n = measure(40);
        let two_n = measure(80);
        assert!(n > 0 && two_n > 0);
        assert!(
            two_n <= 2 * n + 40,
            "SQLite statements grew superlinearly: N={n}, 2N={two_n}"
        );
    }
}
