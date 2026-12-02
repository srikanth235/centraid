//! EVERY RECORD KEEPS ITS EARLIER VALUES: the vault's one history (#1185, principle 5).
//!
//! ## What is kept, and when
//!
//! A commit that changes what a member can see of an entity keeps the entity's state **as it was
//! before the commit**, as one `revision` row (`seq` counts up from one per entity). The state is
//! the entity's own row (its title and its home, `parent_id`), its kind row, and the rows it owns
//! (a person's contact points and dates, an event's guests and reminders, a note's assets, a Locker
//! item's fields), and nothing else (B1: edges, links, a category's budgets and rules, a series'
//! occurrences are outside; see [`shape`]). It is captured at the commit door, never by a command:
//! no command writes history, so no command can forget to. Every revision says who made the
//! change that replaced it ([`Actor`], said by the caller that opened the commit, never inferred
//! from a name) and which grammar it is written in (`revision.shape`, [`SHAPE_VERSION`]).
//!
//! **Before, not after.** The current state already lives in the rows; a history made of the
//! states that were replaced never holds a second copy of what a screen reads, and a creation has
//! no "before", so creating N records writes no history at all. A restore reads the row for the
//! version it wants and writes it back through the same tables an edit writes.
//!
//! ## How the door sees it
//!
//! No TEMP triggers or views are compiled on vault open. While a commit is open, the commit guard's
//! `update_hook` records `(action, table, rowid)` for tracked tables (`entity`, hosts, children,
//! `edge`, `occurrence`, `source`). Before `COMMIT`, [`resolve_touched`] resolves those rowids
//! against the uncommitted writer connection and a read-only WAL snapshot connection (which sees
//! the exact pre-commit database state), computing `updated_at` stamps, search/alert re-index ids,
//! and the entities whose state may have changed. [`settle`] then reads each touched entity's
//! `before` state from the snapshot connection and `after` state from the writer connection via
//! targeted per-kind queries ([`current_state`]), writing a `revision` only when the two differ.
//! A commit that moved nothing a member can see (a follow pass that restates what is held, a
//! stamp) writes no history. Trash, restore and purge move `deleted_at`/`purge_at`, which are not
//! captured: a trashed record is the same record, and a purge takes its history with it
//! (`revision.entity_id` cascades).
//!
//! Every column of a kind's row and its children is captured from the schema ([`Shape`]) unless
//! [`OMITTED`] says why not, so a column added to the baseline is kept from its first edit with no
//! code, and a table or kind the classification in [`TABLES`] does not know fails a test.
//!
//! ## The form
//!
//! `revision.state` is the canonical JSON ([`crate::canonical`]) of
//! `{"entity": {"title", "parent_id"}, "<kind table>": {col: value}, "<child table>": [{col: value}]}`.
//! A key absent from a version was not captured when it was made (an older schema, or a column
//! added since), which a diff reads as "not known", never as a change. The state carries no hash:
//! every blob a version names is a `revision_blob` row ([`BLOB_SLOTS`]: one row of that table
//! says which column, and an app lane adds a row, not code), so the blob collector and the backup
//! read foreign keys alone. A note's words are the one value kept in a cell of their own
//! (`revision.body`, [`CONTENT`]). [`version_state`] puts both back, so there is one state and one
//! place each fact is kept. A commit that leaves a note's words as they
//! were (a title or notebook edit) copies none: that version carries no `note.body`, and a reader
//! takes the words from the next newer version that holds them, else from the note itself. If a
//! later body edit arrives in that quiet session, it starts a new version so the earlier version
//! can still reconstruct the original words without mutating history. Later body saves in the
//! session fold into that new version normally.
//!
//! ## Quiet saves fold with one body-preservation boundary
//!
//! A QUIET save (an editor's autosave, which the caller says it is: `Command::quiet`, never
//! inferred from a name) that continues the session of the newest version writes nothing: that
//! version holds the state before the session began, and the record holds the state now. It
//! continues it when the newest version was itself a quiet save of the same command by the same
//! actor (and origin), no more than [`SESSION_IDLE_MS`] (ten minutes) have passed since the
//! session's last commit, no more than [`SESSION_CAP_MS`] (an hour) since its first, and no sealed
//! cell changed. Any act that offers an Undo is not quiet, so it is a version of its own and ends
//! the session on both sides; a restore is never quiet, whatever its caller said. An Undo
//! (`history.restore_many` at the newest version) writes no version: it removes the version the
//! undone change wrote (`unwind`). A fold moves
//! `revision.touched_at` and nothing else. The
//! exception for a note whose newest quiet version elides its body is deliberate: the first later
//! body change starts a new version to preserve the words needed by the earlier state, and
//! subsequent body saves fold into that new version.
//!
//! A trashed record offers no "Earlier versions" entry ([`offered`]); its versions are kept and the
//! entry returns with the record.
//!
//! ## Secrets, and bytes
//!
//! **A Locker item's sealed cells are kept SEALED** (owner ruling, #1185): a changed password,
//! card number, CVV, note content, one-time-code seed or sealed custom field comes back with a
//! restore like any other column. What is stored is the `lk1:` ciphertext exactly as the live
//! cell holds it (sealed by the core under the member's key, bound to the row's id and the key
//! generation, both of which are kept beside it), copied inside the commit and never opened here:
//! this crate holds no key, so no plaintext of a secret exists in a `revision` row or anywhere
//! else unsealed. Nothing that reads history shows one either: [`earlier_versions`] answers a
//! changed sealed cell as [`MASK`] (a changed secret is seen to have changed, and that is all), and
//! the only door to a value is the core's Locker session, which opens a version's cell with the
//! key behind the member's unlock ([`crate::Vault::locker_sealed_earlier_cell`]). A passkey is
//! state like the rest, its private key sealed the same way and, as it is live, never shown.
//!
//! A version names a blob and copies no bytes: its `revision_blob` row is a foreign key into
//! `blob(hash)`, so the bytes live for as long as the record (and its history) does. A restore of a
//! column that points at something that is gone leaves it as it is ([`Restored::kept_current`]).

mod read;
mod restore;
mod shape;
mod write;

pub(crate) use read::open_snapshot;
pub use read::{
    Change, Earlier, MASK, Record, Version, Who, changed_since, changes_by, count, current_state,
    earlier_versions, edit_version, edit_version_after, head, head_after, offered, record, titles,
    version_state,
};
pub use restore::{Restored, Scope, restore_changes, restore_version};
pub(crate) use shape::tracked_table;
pub use shape::{
    BLOB_SLOTS, BlobSlot, CONTENT, OMITTED, Part, Role, SHAPE_VERSION, Shape, SlotName, TABLES,
    blob_slot, is_sealed, shape,
};
pub use write::{Kept, keep_overlay, overlay_refusal};

use std::collections::{BTreeSet, HashMap};

use rusqlite::hooks::Action;
use rusqlite::types::Value as SqlValue;
use rusqlite::{Connection, OptionalExtension};
use serde_json::Value as Json;

use crate::canonical::canonical_json;
use crate::error::Result;

/// WHO MADE A COMMIT (B4). Said by the caller that opens the commit (the door a command came
/// through, a follow pass), never inferred from a command's name or from `cause`: it is written
/// to `revision.actor` / `revision.origin_id`, and the database ties the two (a store has an
/// origin, nobody else does).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Actor {
    /// The member, by hand: a command, an edit, a restore.
    #[default]
    Member,
    /// The assistant, acting on the member's confirmed word.
    Assistant,
    /// A followed store: what the origin `origin_id` said, not something the member did.
    Store { origin_id: String },
}

impl Actor {
    /// The `revision.actor` value.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Member => "member",
            Self::Assistant => "assistant",
            Self::Store { .. } => "store",
        }
    }

    /// The `revision.origin_id` value: the origin of a store, nothing otherwise.
    #[must_use]
    pub fn origin_id(&self) -> Option<&str> {
        match self {
            Self::Store { origin_id } => Some(origin_id),
            _ => None,
        }
    }
}

/// What a commit tells the history when it settles: the command that made it (`cause`, kept as a
/// diagnostic and compared for equality only), who acted, and whether it is a quiet save.
#[derive(Debug, Clone)]
pub struct Settling {
    pub cause: String,
    pub actor: Actor,
    pub quiet: bool,
}

/// Entities whose rows changed during a commit, derived from the commit's `update_hook` events.
#[derive(Debug, Default)]
pub(crate) struct CommitTouched {
    /// Entities whose `updated_at` should be stamped (changed and not born in this commit).
    pub stamp: BTreeSet<String>,
    /// Entities owed a search re-index and alert refresh.
    pub reindex: BTreeSet<String>,
    /// Entities whose canonical history state may have changed (or that were born).
    pub history: BTreeSet<String>,
    /// Whether any `entity` row was deleted or had its `purge_at` changed.
    pub purge_changed: bool,
}

#[derive(Default, Clone, Copy)]
struct RowEvents {
    inserted: bool,
    updated: bool,
    deleted: bool,
}

fn read_entity_id(connection: &Connection, sql: &str, rowid: i64) -> Result<Option<String>> {
    Ok(connection
        .prepare_cached(sql)?
        .query_row([rowid], |row| crate::id::get_id(row, 0))
        .optional()?)
}

fn read_touch_row(
    connection: &Connection,
    sql: &str,
    rowid: i64,
    touch_count: usize,
) -> Result<Option<(String, Vec<SqlValue>)>> {
    Ok(connection
        .prepare_cached(sql)?
        .query_row([rowid], |row| {
            let id = crate::id::get_id(row, 0)?;
            let mut values = Vec::with_capacity(touch_count);
            for i in 0..touch_count {
                values.push(row.get(i + 1)?);
            }
            Ok((id, values))
        })
        .optional()?)
}

fn mark_edge(rel: &str, from_id: String, to_id: String, reindex: &mut BTreeSet<String>) {
    match rel {
        "contains" | "about" | "with" => {
            reindex.insert(to_id);
        }
        "tagged" => {
            reindex.insert(from_id);
        }
        "related" => {
            reindex.insert(from_id);
            reindex.insert(to_id);
        }
        _ => {}
    }
}

/// Resolve row-level `update_hook` events recorded during a commit into `updated_at` stamps,
/// search/alert re-index ids, and history candidates, using `writer` (uncommitted post-state)
/// and `snapshot` (read-only WAL pre-commit state).
pub(crate) fn resolve_touched(
    writer: &Connection,
    snapshot: &Connection,
    rows: &[(Action, &'static str, i64)],
) -> Result<CommitTouched> {
    if rows.is_empty() {
        return Ok(CommitTouched::default());
    }
    let mut grouped: HashMap<(&'static str, i64), RowEvents> = HashMap::new();
    for &(action, table, rowid) in rows {
        let entry = grouped.entry((table, rowid)).or_default();
        match action {
            Action::SQLITE_INSERT => entry.inserted = true,
            Action::SQLITE_UPDATE => entry.updated = true,
            Action::SQLITE_DELETE => entry.deleted = true,
            _ => {}
        }
    }
    let shape = shape(writer)?;
    let mut out = CommitTouched::default();
    let mut born = BTreeSet::new();

    for ((table, rowid), events) in grouped {
        match table {
            "entity" => {
                if events.inserted
                    && let Some(id) =
                        read_entity_id(writer, "SELECT id FROM entity WHERE rowid = ?1", rowid)?
                {
                    born.insert(id.clone());
                    out.reindex.insert(id.clone());
                    out.history.insert(id);
                }
                if events.deleted {
                    out.purge_changed = true;
                    if let Some(id) =
                        read_entity_id(snapshot, "SELECT id FROM entity WHERE rowid = ?1", rowid)?
                    {
                        out.reindex.insert(id.clone());
                        out.history.insert(id);
                    }
                }
                if events.updated {
                    type EntityCols = (String, String, Option<String>, Option<i64>, Option<i64>);
                    let query = |conn: &Connection| -> Result<Option<EntityCols>> {
                        Ok(conn
                            .prepare_cached(
                                "SELECT id, title, parent_id, deleted_at, purge_at
                                   FROM entity WHERE rowid = ?1",
                            )?
                            .query_row([rowid], |row| {
                                Ok((
                                    crate::id::get_id(row, 0)?,
                                    row.get(1)?,
                                    crate::id::get_opt_id(row, 2)?,
                                    row.get(3)?,
                                    row.get(4)?,
                                ))
                            })
                            .optional()?)
                    };
                    match (query(snapshot)?, query(writer)?) {
                        (Some(s), Some(w)) => {
                            if s.4 != w.4 {
                                out.purge_changed = true;
                            }
                            if s.1 != w.1 || s.2 != w.2 {
                                out.history.insert(w.0.clone());
                                out.stamp.insert(w.0.clone());
                                out.reindex.insert(w.0);
                            } else if s.3 != w.3 || s.4 != w.4 {
                                out.stamp.insert(w.0.clone());
                                out.reindex.insert(w.0);
                            }
                        }
                        (None, Some(w)) => {
                            born.insert(w.0.clone());
                            out.reindex.insert(w.0.clone());
                            out.history.insert(w.0);
                        }
                        (Some(s), None) => {
                            out.purge_changed = true;
                            out.reindex.insert(s.0.clone());
                            out.history.insert(s.0);
                        }
                        (None, None) => {}
                    }
                }
            }
            "edge" => {
                type EdgeRow = (String, String, String, String);
                let query = |conn: &Connection| -> Result<Option<EdgeRow>> {
                    Ok(conn
                        .prepare_cached(
                            "SELECT rel, from_id, to_id, label_id FROM edge WHERE rowid = ?1",
                        )?
                        .query_row([rowid], |row| {
                            Ok((
                                row.get(0)?,
                                crate::id::get_id(row, 1)?,
                                crate::id::get_id(row, 2)?,
                                crate::id::get_label_id(row, 3)?,
                            ))
                        })
                        .optional()?)
                };
                if events.inserted
                    && let Some((rel, from_id, to_id, _)) = query(writer)?
                {
                    mark_edge(&rel, from_id, to_id, &mut out.reindex);
                }
                if events.deleted
                    && let Some((rel, from_id, to_id, _)) = query(snapshot)?
                {
                    mark_edge(&rel, from_id, to_id, &mut out.reindex);
                }
                if events.updated
                    && let (Some(s), Some(w)) = (query(snapshot)?, query(writer)?)
                    && w.0 == "related"
                    && s.3 != w.3
                {
                    out.reindex.insert(w.1);
                    out.reindex.insert(w.2);
                }
            }
            "occurrence" => {
                if (events.inserted || events.updated)
                    && let Some(id) = read_entity_id(
                        writer,
                        "SELECT series_id FROM occurrence WHERE rowid = ?1",
                        rowid,
                    )?
                {
                    out.reindex.insert(id);
                }
                if (events.deleted || events.updated)
                    && let Some(id) = read_entity_id(
                        snapshot,
                        "SELECT series_id FROM occurrence WHERE rowid = ?1",
                        rowid,
                    )?
                {
                    out.reindex.insert(id);
                }
            }
            "source" => {
                type SourceRow = (Option<String>, Option<i64>, Option<String>);
                let query = |conn: &Connection| -> Result<Option<SourceRow>> {
                    Ok(conn
                        .prepare_cached(
                            "SELECT stated, gone_at, entity_id FROM source WHERE rowid = ?1",
                        )?
                        .query_row([rowid], |row| {
                            Ok((row.get(0)?, row.get(1)?, crate::id::get_opt_id(row, 2)?))
                        })
                        .optional()?)
                };
                if events.inserted
                    && let Some((_, _, Some(eid))) = query(writer)?
                {
                    out.reindex.insert(eid);
                }
                if events.deleted
                    && let Some((_, _, Some(eid))) = query(snapshot)?
                {
                    out.reindex.insert(eid);
                }
                if events.updated
                    && let Some(w) = query(writer)?
                    && let Some(eid) = w.2.clone()
                    && query(snapshot)?.as_ref() != Some(&w)
                {
                    out.reindex.insert(eid);
                }
            }
            _ => {
                let Some(part) = shape.part(table) else {
                    continue;
                };
                match part.role {
                    Role::Host => {
                        if events.inserted
                            && let Some(id) = read_entity_id(writer, &part.via_by_rowid_sql, rowid)?
                        {
                            out.history.insert(id);
                        }
                        if events.deleted
                            && let Some(id) =
                                read_entity_id(snapshot, &part.via_by_rowid_sql, rowid)?
                        {
                            out.history.insert(id);
                        }
                        if events.updated {
                            let touch_n = part.touch_columns.len();
                            let snap =
                                read_touch_row(snapshot, &part.touch_by_rowid_sql, rowid, touch_n)?;
                            let writ =
                                read_touch_row(writer, &part.touch_by_rowid_sql, rowid, touch_n)?;
                            if let Some((ref id, _)) = snap {
                                out.history.insert(id.clone());
                            }
                            if let Some((ref id, _)) = writ {
                                out.history.insert(id.clone());
                            }
                            if !part.touch_columns.is_empty()
                                && let (Some(s), Some(w)) = (snap, writ)
                                && s.1 != w.1
                            {
                                out.stamp.insert(w.0.clone());
                                out.reindex.insert(w.0);
                            }
                        }
                    }
                    Role::Child { .. } => {
                        if events.inserted
                            && let Some(id) = read_entity_id(writer, &part.via_by_rowid_sql, rowid)?
                        {
                            out.history.insert(id.clone());
                            out.stamp.insert(id.clone());
                            out.reindex.insert(id);
                        }
                        if events.deleted
                            && let Some(id) =
                                read_entity_id(snapshot, &part.via_by_rowid_sql, rowid)?
                        {
                            out.history.insert(id.clone());
                            out.stamp.insert(id.clone());
                            out.reindex.insert(id);
                        }
                        if events.updated {
                            let touch_n = part.touch_columns.len();
                            let snap =
                                read_touch_row(snapshot, &part.touch_by_rowid_sql, rowid, touch_n)?;
                            let writ =
                                read_touch_row(writer, &part.touch_by_rowid_sql, rowid, touch_n)?;
                            if let Some((ref id, _)) = snap {
                                out.history.insert(id.clone());
                            }
                            if let Some((ref id, _)) = writ {
                                out.history.insert(id.clone());
                            }
                            if snap != writ
                                && let Some((id, _)) = writ.or(snap)
                            {
                                out.stamp.insert(id.clone());
                                out.reindex.insert(id);
                            }
                        }
                    }
                    Role::Entity | Role::Outside(_) => {}
                }
            }
        }
    }

    for id in &born {
        out.stamp.remove(id);
    }
    Ok(out)
}

/// Whether `hash` is named by a [`BLOB_SLOTS`] column on `snapshot` (pre-commit state) for an
/// entity that still exists in `writer` (post-commit state). Such a blob will be claimed by a
/// `revision_blob` row when the commit settles, so mid-commit collection must not delete it.
pub(crate) fn is_pending_blob(
    writer: &Connection,
    snapshot: &Connection,
    hash: &str,
) -> Result<bool> {
    let Some(hash_bytes) = crate::blob::decode_hash(hash) else {
        return Ok(false);
    };
    let shape = shape(writer)?;
    for slot in BLOB_SLOTS {
        let Some(part) = shape.part(slot.table) else {
            continue;
        };
        let via = part.via();
        let sql = format!(
            "SELECT \"{via}\" FROM \"{}\" WHERE \"{}\" = ?1",
            slot.table, slot.column
        );
        let mut statement = snapshot.prepare_cached(&sql)?;
        let ids: Vec<Vec<u8>> = statement
            .query_map([hash_bytes.as_slice()], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        for id in ids {
            let alive: bool = writer
                .prepare_cached("SELECT EXISTS (SELECT 1 FROM entity WHERE id = ?1)")?
                .query_row([id.as_slice()], |row| row.get(0))?;
            if alive {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Close the history of a commit: for each entity the commit touched, keep its earlier state
/// (read from `snapshot`) if it is not the state it has now (read from `writer`). Called with the
/// body's writes made, before `COMMIT`.
///
/// Returns actual changed entities and their settled revision heads. Born rows have head zero;
/// no-op writes and entities deleted by this commit are omitted.
/// Whether a commit left `id`'s versioned state as it found it: a use or a flag changes columns the
/// history leaves out, so it is not an edit and moves no `edit_version`.
pub(crate) fn state_unchanged(
    writer: &Connection,
    snapshot: &Connection,
    id: &str,
) -> Result<bool> {
    let (Some(after), Some(before)) = (current_state(writer, id)?, current_state(snapshot, id)?)
    else {
        return Ok(false);
    };
    Ok(canonical_json(&before)? == canonical_json(&after)?)
}

pub(crate) fn settle(
    writer: &Connection,
    snapshot: &Connection,
    entities: &BTreeSet<String>,
    now: &str,
    settling: &Settling,
) -> Result<Vec<crate::log::SettledEntity>> {
    let mut settled_entities = Vec::new();
    for id in entities {
        // An entity that is gone (a purge) has no history to add: its rows go with it.
        let Some(after) = current_state(writer, id)? else {
            continue;
        };
        let before = current_state(snapshot, id)?;
        if let Some(ref before_val) = before
            && canonical_json(before_val)? == canonical_json(&after)?
        {
            continue;
        }
        let created = before.is_none();
        if let Some(before) = before
            && !(settling.quiet && folds(writer, id, &before, &after, now, settling)?)
        {
            keep(writer, id, &before, &after, now, settling)?;
        }
        settled_entities.push(crate::log::SettledEntity {
            id: id.clone(),
            created,
            revision_head: head(writer, id)?,
            edit_version: edit_version(writer, id)?,
        });
    }
    Ok(settled_entities)
}

/// Take back the version `seq` of `id` that an Undo just restored: the edit it undid is gone, so
/// is the version that edit wrote, and this commit keeps no version of the state it replaced. A
/// caller unwinds only the entity's newest version, the one the undone commit wrote.
///
/// # Errors
/// A database error.
pub(crate) fn unwind(tx: &crate::log::CommitTx<'_>, id: &str, seq: i64) -> Result<()> {
    tx.mark_unwound(id);
    tx.connection().execute(
        "DELETE FROM revision WHERE entity_id = ?1 AND seq = ?2",
        rusqlite::params![crate::id::parse_id_bytes(id)?, seq],
    )?;
    Ok(())
}

/// How long a quiet-save session may sit idle before the next quiet save starts a new version.
pub const SESSION_IDLE_MS: i64 = 10 * 60 * 1000;

/// How long a quiet-save session lasts at most, from its first commit, however steadily the
/// member keeps typing: a long sitting leaves a version at least this often.
pub const SESSION_CAP_MS: i64 = 60 * 60 * 1000;

/// Whether this QUIET save continues the session of the entity's newest version, so it writes
/// no version of its own: that version already holds the state before the session began, and
/// the state now is the entity's own. All of: the newest version was itself written by a quiet
/// save of the same command (so a star, a rename from a menu, a restore, an undo or any other
/// act that offers one in between has ended the session on both sides) by the same actor (and,
/// for a store, the same origin), the command is not the history's own, no secret was sealed
/// anew, the last commit of the session was at most [`SESSION_IDLE_MS`] ago and its first at most
/// [`SESSION_CAP_MS`] ago. A note body that would become unrecoverable starts a new version; the
/// immutable earlier revision keeps using the newer revision's body as its source. Only
/// `touched_at` moves on the version a save folds into.
pub(crate) fn folds(
    connection: &Connection,
    id: &str,
    before: &Json,
    after: &Json,
    now: &str,
    settling: &Settling,
) -> Result<bool> {
    type Newest = (
        i64,
        i64,
        Option<i64>,
        String,
        String,
        Option<String>,
        bool,
        bool,
    );
    let id_bytes = crate::id::parse_id_bytes(id)?;
    let newest: Option<Newest> = connection
        .query_row(
            "SELECT seq, at, touched_at, cause, actor, origin_id, autosave, body IS NULL
               FROM revision WHERE entity_id = ?1 ORDER BY seq DESC LIMIT 1",
            [id_bytes],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    crate::id::get_opt_id(row, 5)?,
                    row.get(6)?,
                    row.get(7)?,
                ))
            },
        )
        .optional()?;
    let Some((seq, first, touched, newest_cause, actor, origin_id, quiet, body_elided)) = newest
    else {
        return Ok(false);
    };
    let same_actor =
        actor == settling.actor.code() && origin_id.as_deref() == settling.actor.origin_id();
    if !quiet || newest_cause != settling.cause || !same_actor {
        return Ok(false);
    }
    let Some(at_now) = crate::clock::parse_iso_ms(now) else {
        return Ok(false);
    };
    let last = touched.unwrap_or(first);
    if at_now - last > SESSION_IDLE_MS || at_now - first > SESSION_CAP_MS {
        return Ok(false);
    }
    if sealed_changed(connection, before, after)? {
        return Ok(false);
    }
    if note_body_would_be_lost(before, after, body_elided) {
        return Ok(false);
    }
    connection.execute(
        "UPDATE revision SET touched_at = ?3 WHERE entity_id = ?1 AND seq = ?2",
        rusqlite::params![id_bytes, seq, at_now],
    )?;
    Ok(true)
}

/// A note's body can be elided from a title-only version because the live note still has those
/// words. If a later body edit tried to fold into that session, the body would no longer be live
/// and could not be reconstructed. Keep that edit as a new version instead.
fn note_body_would_be_lost(before: &Json, after: &Json, body_elided: bool) -> bool {
    if !body_elided {
        return false;
    }
    let (Some(old_body), Some(new_body)) = (
        before.pointer("/note/body").and_then(Json::as_str),
        after.pointer("/note/body").and_then(Json::as_str),
    ) else {
        return false;
    };
    old_body != new_body
}

/// Whether a sealed cell (a Locker secret) differs between two states: a changed secret is
/// always a version of its own.
fn sealed_changed(connection: &Connection, before: &Json, after: &Json) -> Result<bool> {
    let shape = shape::shape(connection)?;
    for part in &shape.parts {
        let sealed: Vec<&String> = part
            .columns
            .iter()
            .filter(|column| shape::is_sealed(part.name, column))
            .collect();
        if sealed.is_empty() {
            continue;
        }
        let cells = |state: &Json| -> Json {
            let rows: Vec<&Json> = match state.get(part.name) {
                Some(Json::Array(rows)) => rows.iter().collect(),
                Some(row @ Json::Object(_)) => vec![row],
                _ => Vec::new(),
            };
            Json::Array(
                rows.into_iter()
                    .map(|row| {
                        Json::Array(
                            sealed
                                .iter()
                                .map(|column| {
                                    row.get(column.as_str()).cloned().unwrap_or(Json::Null)
                                })
                                .collect(),
                        )
                    })
                    .collect(),
            )
        };
        if cells(before) != cells(after) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Write one version: `state` is the entity's state before the commit, `after` what the commit
/// left. A note's words the commit did not change are not copied (a title-only edit keeps no
/// body): the version carries no `note.body`, and a reader takes the words from the next newer
/// version that holds them, else from the note as it is ([`read::fill_body`]). Every blob the
/// state names leaves the JSON for a `revision_blob` row ([`BLOB_SLOTS`]).
pub(crate) fn keep(
    connection: &Connection,
    id: &str,
    state: &Json,
    after: &Json,
    now: &str,
    settling: &Settling,
) -> Result<()> {
    let now_ms =
        crate::clock::parse_iso_ms(now).ok_or_else(|| crate::error::VaultError::InvalidInput {
            name: "at".to_owned(),
            detail: "not an ISO-8601 UTC instant".to_owned(),
        })?;
    let id_bytes = crate::id::parse_id_bytes(id)?;
    let origin_bytes = crate::id::parse_opt_id_bytes(settling.actor.origin_id())?;
    let mut parsed = state.clone();
    let words_unchanged = {
        let now_words = after.pointer("/note/body");
        now_words.is_some() && parsed.pointer("/note/body") == now_words
    };
    if words_unchanged && let Some(row) = parsed.get_mut("note").and_then(Json::as_object_mut) {
        row.remove("body");
    }
    // The note's words come out of the JSON into their own cell.
    let mut body: Option<String> = None;
    for (table, column) in CONTENT {
        let taken = parsed
            .get_mut(*table)
            .and_then(Json::as_object_mut)
            .and_then(|row| row.remove(*column));
        if let Some(Json::String(words)) = taken {
            body = Some(words);
        }
    }
    let blobs = lift_blobs(&mut parsed);
    let seq = edit_version(connection, id)?;
    connection
        .prepare_cached(
            "INSERT INTO revision (entity_id, seq, at, actor, origin_id, cause, shape, state, body, autosave)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        )?
        .execute(rusqlite::params![
            id_bytes,
            seq,
            now_ms,
            settling.actor.code(),
            origin_bytes,
            settling.cause,
            SHAPE_VERSION,
            canonical_json(&parsed)?,
            body,
            settling.quiet,
        ])?;
    let mut claim = connection.prepare_cached(
        "INSERT INTO revision_blob (entity_id, seq, slot, blob, media_type)
         VALUES (?1, ?2, ?3, ?4, ?5)",
    )?;
    for lifted in &blobs {
        let hash_bytes = crate::blob::require_hash("blob", &lifted.hash)?;
        claim.execute(rusqlite::params![
            id_bytes,
            seq,
            lifted.slot,
            hash_bytes.as_slice(),
            lifted.media_type
        ])?;
    }
    // The words this version replaced are findable, in the same commit that replaced them.
    crate::index::version_kept(connection, id, seq, &parsed, body.as_deref())?;
    Ok(())
}

/// One blob a state named, taken out of it.
struct Lifted {
    slot: String,
    hash: String,
    media_type: Option<String>,
}

/// Take every [`BLOB_SLOTS`] column (and the media type kept beside it) out of a state, so the JSON
/// holds no hash. Returns what was taken, by slot.
fn lift_blobs(state: &mut Json) -> Vec<Lifted> {
    let mut lifted = Vec::new();
    for slot in BLOB_SLOTS {
        let Some(table) = state.get_mut(slot.table) else {
            continue;
        };
        match (slot.slot, table) {
            (SlotName::One(name), Json::Object(row)) => {
                if let Some(taken) = take(row, slot, name) {
                    lifted.push(taken);
                }
            }
            (SlotName::PerRow(prefix), Json::Array(rows)) => {
                for row in rows.iter_mut().filter_map(Json::as_object_mut) {
                    let Some(row_id) = row.get("id").and_then(Json::as_str).map(str::to_owned)
                    else {
                        continue;
                    };
                    if let Some(taken) = take(row, slot, &format!("{prefix}:{row_id}")) {
                        lifted.push(taken);
                    }
                }
            }
            _ => {}
        }
    }
    lifted
}

fn take(row: &mut serde_json::Map<String, Json>, slot: &BlobSlot, name: &str) -> Option<Lifted> {
    // An empty column stays in the state as `null`: it holds no hash, and a restore needs to know
    // the version had none.
    let Some(Json::String(hash)) = row.get(slot.column) else {
        return None;
    };
    let hash = hash.clone();
    row.remove(slot.column);
    let media_type = slot
        .media_type
        .and_then(|column| row.remove(column))
        .and_then(|value| value.as_str().map(str::to_owned));
    Some(Lifted {
        slot: name.to_owned(),
        hash,
        media_type,
    })
}
