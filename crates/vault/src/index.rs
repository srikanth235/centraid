mod batch;
mod erase;
use std::collections::BTreeSet;

use rusqlite::{Connection, OptionalExtension};

use crate::error::Result;
use crate::model::Kind;

mod geo;
mod parts;
mod past;
mod projection;
mod text;
pub use projection::{Entry, app_of, entries_for, kind_mask};

pub use geo::{GeoPoint, VIEWPORT, viewport};
pub(crate) use past::version_kept;
pub use past::{EARLIER_COLUMNS, EARLIER_KINDS, earlier_texts};
pub use text::{MIN_PHONE_DIGITS, SEARCHABLE, text_of, untitled_label};

/// The version of `text::index_words` (and so of what the index file holds). `index_state.tokenizer`
/// records it, and an index file written under another version is founded again, not trusted. Raise
/// it with any change to the tokenizer or to the fold in `centraid_ontology::text`.
pub const TOKENIZER_VERSION: i64 = 4;

/// How many entities a commit writes into the index file itself, right after it commits (the
/// rest stay owed, durably, for the idle pass): a bulk import never holds the vault for the
/// length of its whole index.
pub const INLINE_COMMIT: usize = 1_000;

/// How many entities a label's title feeds that one commit queues for the commit's own pass.
pub const INLINE_DEPENDENTS: usize = 50;

/// How many rows one idle-pass batch writes (a label's members count as that many).
pub const OWED_BATCH: usize = INLINE_DEPENDENTS;

/// THE COMMIT'S SIDE OF THE INDEX (A15). The index file is a second database file and WAL gives no
/// atomic transaction across two files, so a commit never writes it: it writes `search_owed`, in
/// `vault.db`, in the same transaction as the change, and [`after_commit`] (and the idle pass,
/// [`drain_batch`]) write the index file afterwards and only then clear what they wrote. A kill
/// between the two leaves the rows owed, and writing a row twice is the same as writing it once.
///
pub fn reindex(connection: &Connection, touched: &BTreeSet<String>) -> Result<()> {
    let mut work = touched.clone();
    for id in touched {
        let mut piece = dependents_after(connection, id, "", INLINE_DEPENDENTS + 1)?;
        if piece.len() > INLINE_DEPENDENTS {
            piece.truncate(INLINE_DEPENDENTS);
            // Restarts the walk at this piece's end: what is before it is queued whole below.
            let id_bytes = crate::id::parse_id_bytes(id)?;
            let after_bytes = piece
                .last()
                .map(|last| crate::id::parse_id_bytes(last))
                .transpose()?;
            connection
                .prepare_cached(
                    "INSERT INTO search_owed (n, after) SELECT n, ?2 FROM entity WHERE id = ?1
                     ON CONFLICT (n) DO UPDATE SET after = excluded.after",
                )?
                .execute(rusqlite::params![id_bytes, after_bytes])?;
        }
        work.extend(piece);
    }
    for id in &work {
        queue_id(connection, id)?;
    }
    Ok(())
}

/// Owe the index file one entity, by id. A kind nobody searches (a reading, a flag) is never
/// queued: the writer owes the index nothing for it.
pub(crate) fn queue_id(connection: &Connection, id: &str) -> Result<()> {
    let id_bytes = crate::id::parse_id_bytes(id)?;
    let row: Option<(i64, String)> = connection
        .prepare_cached("SELECT n, kind FROM entity WHERE id = ?1")?
        .query_row([id_bytes], |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()?;
    if let Some((n, kind)) = row
        && (crate::alerts::TARGET_KINDS.contains(&kind.as_str())
            || Kind::parse(&kind).is_some_and(|kind| SEARCHABLE.contains(&kind)))
    {
        queue(connection, n)?;
    }
    Ok(())
}

/// Owe the index file the entity numbered `n`: durably in `vault.db` (the change's own
/// transaction), and on this connection's scratch list of what the commit just queued, so the
/// commit's own pass knows what to write without scanning the queue.
fn queue(connection: &Connection, n: i64) -> Result<()> {
    connection
        .prepare_cached("INSERT INTO search_owed (n) VALUES (?1) ON CONFLICT (n) DO NOTHING")?
        .execute([n])?;
    connection
        .prepare_cached("INSERT OR IGNORE INTO temp.centraid_index_recent (n) VALUES (?1)")?
        .execute([n])?;
    Ok(())
}

/// The connection's scratch tables the commit leaves for its own after-commit pass. They are
/// temp objects: they live on this connection only and a rollback takes their rows with it. What
/// they hold is only ever an optimisation or a clean-up of the durable queue: a kill loses them
/// and nothing else.
///
/// * `centraid_index_recent`: the `n`s this commit queued.
pub(crate) fn install(connection: &Connection) -> Result<()> {
    batch::install(connection)?;
    connection.execute_batch(
        "CREATE TEMP TABLE IF NOT EXISTS centraid_index_recent (n INTEGER PRIMARY KEY);
         CREATE TEMP TABLE IF NOT EXISTS centraid_index_edge (id BLOB PRIMARY KEY) WITHOUT ROWID;
         CREATE TEMP TABLE IF NOT EXISTS centraid_index_occurrence (
             n INTEGER NOT NULL, original_start TEXT NOT NULL, PRIMARY KEY(n, original_start)
         ) WITHOUT ROWID;",
    )?;
    // edge is WITHOUT ROWID, so SQLite's update_hook cannot supply its changed endpoints.
    let endpoints = |row: &str| {
        format!(
            "INSERT INTO centraid_index_edge(id)
         SELECT {row}.from_id WHERE {row}.rel IN ('about','with','depicts','tagged','related')
         UNION ALL SELECT {row}.to_id WHERE {row}.rel IN ('attached','contains','related') ON CONFLICT(id) DO NOTHING;"
        )
    };
    let old = endpoints("old");
    let new = endpoints("new");
    connection.execute_batch(&format!(
        "CREATE TEMP TRIGGER IF NOT EXISTS centraid_index_edge_insert AFTER INSERT ON main.edge BEGIN {new} END;
         CREATE TEMP TRIGGER IF NOT EXISTS centraid_index_edge_delete AFTER DELETE ON main.edge BEGIN {old} END;
         CREATE TEMP TRIGGER IF NOT EXISTS centraid_index_edge_update AFTER UPDATE OF from_id,to_id,rel,label_key ON main.edge
         BEGIN {old} {new} END;"
    ))?;
    Ok(())
}

pub(crate) fn queue_edge_changes(connection: &Connection) -> Result<()> {
    let mut stmt = connection.prepare_cached("SELECT id FROM temp.centraid_index_edge")?;
    for id in stmt.query_map([], |r| crate::id::get_id(r, 0))? {
        queue_id(connection, &id?)?;
    }
    connection.execute("DELETE FROM temp.centraid_index_edge", [])?;
    Ok(())
}

/// A missing hint falls back to comparing the series. After a restart the durable queue
/// can contain older changes whose original starts are no longer known on this connection.
pub(crate) fn remember_occurrences(
    connection: &Connection,
    touched: &BTreeSet<(String, String)>,
) -> Result<()> {
    for (series, start) in touched {
        let id = crate::id::parse_id_bytes(series)?;
        connection.prepare_cached(
            "DELETE FROM temp.centraid_index_occurrence WHERE n=(SELECT e.n FROM entity e JOIN search_owed o USING(n) WHERE e.id=?1)"
        )?.execute([id])?;
        connection.prepare_cached(
            "INSERT OR IGNORE INTO temp.centraid_index_occurrence(n,original_start)
             SELECT n,?2 FROM entity e WHERE id=?1 AND NOT EXISTS (SELECT 1 FROM search_owed o WHERE o.n=e.n)"
        )?.execute(rusqlite::params![id, start])?;
    }
    Ok(())
}

/// Whether a table is one of this module's scratch tables (not a change a screen reads).
pub(crate) fn is_scratch(table: &str) -> bool {
    table.starts_with("centraid_index_")
}

/// The ids [`DEPENDENTS`] names for `id` after `after`, in id order, at most `limit`.
fn dependents_after(
    connection: &Connection,
    id: &str,
    after: &str,
    limit: usize,
) -> Result<Vec<String>> {
    let id_bytes = crate::id::parse_id_bytes(id)?;
    let after_bytes = if after.is_empty() {
        Vec::new()
    } else {
        crate::id::parse_id_bytes(after)?.to_vec()
    };
    // `?1` is the touched id in every arm of the union; `?2` and `?3` bound the piece.
    let sql =
        format!("SELECT DISTINCT dep FROM ({DEPENDENTS}) WHERE dep > ?2 ORDER BY dep LIMIT ?3");
    Ok(connection
        .prepare_cached(&sql)?
        .query_map(
            rusqlite::params![
                id_bytes,
                after_bytes,
                i64::try_from(limit).unwrap_or(i64::MAX)
            ],
            |row| crate::id::get_id(row, 0),
        )?
        .collect::<rusqlite::Result<_>>()?)
}

/// How many rows are owed, counted up to a thousand (the queue of a restored vault is every
/// entity, and a caller asks "is there more", not "how many").
///
/// # Errors
/// SQLite's refusal.
pub fn owed_count(connection: &Connection) -> Result<usize> {
    Ok(usize::try_from(connection.query_row(
        "SELECT count(*) FROM (SELECT 1 FROM search_owed LIMIT 1000)",
        [],
        |row| row.get::<_, i64>(0),
    )?)
    .unwrap_or(0))
}

/// Whether the index file owes anything.
///
/// # Errors
/// SQLite's refusal.
pub fn owed(connection: &Connection) -> Result<usize> {
    Ok(
        connection.query_row("SELECT EXISTS (SELECT 1 FROM search_owed)", [], |row| {
            row.get::<_, i64>(0)
        })? as usize,
    )
}

/// Whatever a touched entity's title is part of the text of: one parameter, the
/// touched id, and one arm per way a thing is labelled. Each arm is an indexed
/// lookup and answers nothing for an entity that labels nothing, so asking it of
/// every touched id costs a handful of probes.
///
/// A link added or removed (a tag put on a note, a photograph put in an album)
/// is not a touch of the label, so the writer marks the
/// labelled end through the edge triggers.
const DEPENDENTS: &str = "\
    SELECT id AS dep FROM entity WHERE parent_id = ?1
    UNION ALL SELECT id FROM event WHERE place_id = ?1
    UNION ALL SELECT id FROM photo WHERE place_id = ?1
    UNION ALL SELECT id FROM activity WHERE place_id = ?1
    UNION ALL SELECT id FROM activity WHERE type_id = ?1
    UNION ALL SELECT txn_id FROM txn_split WHERE category_id = ?1
    UNION ALL SELECT id FROM txn WHERE account_id = ?1
    UNION ALL SELECT account_id FROM money_repeat WHERE to_account_id = ?1
    UNION ALL SELECT event_id FROM event_guest WHERE person_id = ?1
    UNION ALL SELECT from_id FROM edge WHERE to_id = ?1 AND rel IN ('tagged','depicts','with')
    UNION ALL SELECT to_id FROM edge WHERE from_id = ?1 AND rel IN ('contains','attached')
    UNION ALL SELECT from_id FROM edge WHERE label_id = ?1
    UNION ALL SELECT to_id FROM edge WHERE label_id = ?1";

/// How many live searchable entities one [`rebuild`] chunk processes at a time.
const REBUILD_CHUNK: usize = 1_000;

/// Throw the index file's contents away and write them again from the rows: every table in it
/// (the alerts included: `alerts::sync` writes them from the reminder rows) is emptied and
/// rebuilt in bounded set-based chunks.
///
/// What a restored vault runs, and what the tests compare the incremental index with. May be
/// called inside a commit (then it is that commit's writes).
///
/// # Errors
/// SQLite's refusal.
pub fn rebuild(connection: &Connection, now: i64) -> Result<()> {
    in_tx(connection, |connection| {
        connection.execute_batch("INSERT INTO search(search) VALUES('delete-all'); DELETE FROM search_entry; DELETE FROM search_part;
            DELETE FROM search_word; DELETE FROM search_lexicon; DELETE FROM search_lexicon_kind; INSERT INTO search_gram(search_gram) VALUES('delete-all');
            INSERT INTO search_past(search_past) VALUES('delete-all'); DELETE FROM search_past_doc; DELETE FROM search_history_body; DELETE FROM search_history_word; DELETE FROM search_history_state; DELETE FROM geo; DELETE FROM alert; DELETE FROM ix.index_state;")?;
        write_state(connection, 0, 0)?;
        projection::seed_catalog(connection)
    })?;
    connection.execute("DELETE FROM search_owed", [])?;
    rebuild_fts_from(connection, 0, now)
}

/// Resume an interrupted [`rebuild`] from `ix.index_state.built_through_n`, processing all
/// remaining searchable entities with `entity.n > built_through_n`, publishing `ready = 1` in a
/// final transaction, and draining any rows left in `search_owed`.
///
/// # Errors
/// SQLite's refusal.
pub fn resume_rebuild(connection: &Connection, now: i64) -> Result<()> {
    let state: Option<(i64, i64)> = connection
        .query_row(
            "SELECT ready, built_through_n FROM ix.index_state WHERE id = 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    match state {
        None => rebuild(connection, now)?,
        Some((0, built_through_n)) => rebuild_fts_from(connection, built_through_n, now)?,
        Some((_, _)) => {}
    }
    while drain_batch(connection, REBUILD_CHUNK, now)? > 0 {}
    Ok(())
}

fn rebuild_fts_from(connection: &Connection, start_after_n: i64, now: i64) -> Result<()> {
    let mut after = start_after_n;
    loop {
        let numbers = connection
            .prepare_cached("SELECT n FROM entity WHERE n>?1 ORDER BY n LIMIT ?2")?
            .query_map(rusqlite::params![after, REBUILD_CHUNK as i64], |r| {
                r.get::<_, i64>(0)
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let Some(&last) = numbers.last() else {
            break;
        };
        in_tx(connection, |connection| {
            for &n in &numbers {
                apply_n(connection, n, now)?;
            }
            connection.execute(
                "UPDATE ix.index_state SET built_through_n=?1 WHERE id=1",
                [last],
            )?;
            Ok(())
        })?;
        after = last;
    }
    in_tx(connection, |connection| {
        connection.execute("UPDATE ix.index_state SET ready=1 WHERE id=1", [])?;
        Ok(())
    })?;
    optimize(connection);
    Ok(())
}

/// Owe the index file every entity: what a refounded or restored index file needs written. A kind
/// nobody searches costs the pass three empty deletes (a reading is not queued by the writer, but a
/// file founded again owes every row, because it cannot know what the lost file held).
///
/// # Errors
/// SQLite's refusal.
pub fn owe_everything(connection: &Connection) -> Result<()> {
    connection.execute(
        "INSERT INTO search_owed (n) SELECT n FROM entity WHERE true ON CONFLICT (n) DO NOTHING",
        [],
    )?;
    Ok(())
}

/// Let SQLite re-analyse the tables whose shape changed enough since they were
/// last analysed (`PRAGMA optimize`), reading at most 1,000 index entries of
/// each so that the cost is bounded however large the vault is.
///
/// Called when a vault closes and when the index is rebuilt. **A failure is
/// ignored**: the statistics are advisory (without them a plan is slower, never
/// wrong), and neither a close nor a rebuild may fail for the sake of them.
pub(crate) fn optimize(connection: &Connection) {
    let _ = connection.execute_batch("PRAGMA analysis_limit = 1000; PRAGMA optimize;");
}

/// Run `body` as one transaction, unless the caller already holds one (then it is the caller's).
pub(crate) fn in_tx<T>(
    connection: &Connection,
    body: impl FnOnce(&Connection) -> Result<T>,
) -> Result<T> {
    if batch::active(connection)? {
        return body(connection);
    }
    let owns = connection.is_autocommit();
    if owns {
        connection.execute_batch("BEGIN IMMEDIATE")?;
    }
    let run = || {
        batch::begin(connection)?;
        let value = body(connection)?;
        batch::finish(connection)?;
        Ok(value)
    };
    let result = run();
    if owns {
        match &result {
            Ok(_) => {
                connection.execute_batch("COMMIT")?;
            }
            Err(_) => {
                let _ = connection.execute_batch("ROLLBACK");
            }
        }
    }
    result
}

/// What an owed row asked and what became of it, for the vault's side to settle.
#[derive(Debug)]
enum Settled {
    /// The entity itself was written (or removed).
    Whole(i64),
    /// A label's members were written up to `now`; `None` is the end of them.
    Members {
        n: i64,
        was: String,
        now: Option<String>,
    },
}

/// WRITE THE NEXT BATCH OF WHAT THE INDEX OWES: up to `limit` whole-entity rows (`after` is NULL), or,
/// when there are none, one label's next `limit` members. The index file is written first, in a
/// transaction of its own; only then are the rows cleared in `vault.db`, in another. A kill between
/// the two leaves them owed and they are written again, to the same result.
///
/// Returns how many rows are still owed (counted up to a thousand).
///
/// # Errors
/// SQLite's refusal. Nothing is cleared that was not written.
pub fn drain_batch(connection: &Connection, limit: usize, now: i64) -> Result<usize> {
    let limit = limit.max(1);
    let sql_limit = i64::try_from(limit).unwrap_or(i64::MAX);
    let whole: Vec<i64> = connection
        .prepare_cached("SELECT n FROM search_owed WHERE after IS NULL ORDER BY n LIMIT ?1")?
        .query_map([sql_limit], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let members: Option<(i64, String)> = if whole.is_empty() {
        connection
            .prepare_cached(
                "SELECT n, after FROM search_owed WHERE after IS NOT NULL ORDER BY n LIMIT 1",
            )?
            .query_row([], |row| Ok((row.get(0)?, crate::id::get_id(row, 1)?)))
            .optional()?
    } else {
        None
    };
    if whole.is_empty() && members.is_none() {
        merge(connection)?;
        return Ok(0);
    }
    let settled = in_tx(connection, |connection| {
        write_rows(connection, &whole, members.as_ref(), limit, now)
    })?;
    crate::stage::reached(crate::stage::Stage::IndexWritten)?;
    in_tx(connection, |connection| settle(connection, &settled))?;
    merge(connection)?;
    owed_count(connection)
}

/// The commit's own pass: write into the index file what the commit that just landed queued (up
/// to [`INLINE_COMMIT`] entities; the rest is owed for the idle pass), so a screen that reads
/// after its write reads its own change. **It never fails the commit**: the commit is durable,
/// and a pass that could not finish leaves its rows owed.
///
/// Returns what a search is told of the commit: one [`search_change`] per kind it queued.
pub(crate) fn after_commit(connection: &Connection, now: i64) -> Vec<String> {
    let changes = queued_changes(connection).unwrap_or_else(|_| vec![SEARCH_ANY.to_owned()]);
    if let Err(error) = catch_up(connection, now) {
        tracing::warn!(%error, "the index file is behind; the idle pass writes it");
    }
    changes
}

/// The change every open search covers, whatever it looks through.
pub const SEARCH_ANY: &str = "search:*";

/// The change an open search of `kind` covers, reported with a commit's tables.
#[must_use]
pub fn search_change(kind: &str) -> String {
    format!("search:{kind}")
}

/// Whether `change` reaches a search of `kinds` (none means every kind).
#[must_use]
pub fn search_covers(kinds: &[String], change: &str) -> bool {
    change.strip_prefix("search:").is_some_and(|kind| {
        kind == "*" || kinds.is_empty() || kinds.iter().any(|covered| covered == kind)
    })
}

fn queued_changes(connection: &Connection) -> Result<Vec<String>> {
    let kinds = connection
        .prepare_cached(
            "SELECT DISTINCT e.kind FROM temp.centraid_index_recent r LEFT JOIN entity e USING (n)",
        )?
        .query_map([], |row| row.get::<_, Option<String>>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(kinds
        .into_iter()
        .map(|kind| kind.map_or_else(|| SEARCH_ANY.to_owned(), |kind| search_change(&kind)))
        .collect())
}

fn catch_up(connection: &Connection, now: i64) -> Result<()> {
    let busy: bool = connection.query_row(
        "SELECT EXISTS (SELECT 1 FROM temp.centraid_index_recent)",
        [],
        |row| row.get(0),
    )?;
    if !busy {
        return Ok(());
    }
    let whole: Vec<i64> = connection
        .prepare_cached("SELECT n FROM temp.centraid_index_recent ORDER BY n LIMIT ?1")?
        .query_map([INLINE_COMMIT as i64], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    // What did not fit stays in `search_owed`, which is the durable record; the scratch list is
    // only this pass's.
    connection.execute("DELETE FROM temp.centraid_index_recent", [])?;
    let settled = in_tx(connection, |connection| {
        write_rows(connection, &whole, None, 0, now)
    })?;
    crate::stage::reached(crate::stage::Stage::IndexWritten)?;
    in_tx(connection, |connection| settle(connection, &settled))?;
    Ok(())
}

/// Write the index file's side of some owed rows. Called inside a transaction on the index file.
fn write_rows(
    connection: &Connection,
    whole: &[i64],
    members: Option<&(i64, String)>,
    limit: usize,
    now: i64,
) -> Result<Vec<Settled>> {
    ensure_state(connection)?;
    let mut settled = Vec::with_capacity(whole.len() + 1);
    for &n in whole {
        apply_n(connection, n, now)?;
        settled.push(Settled::Whole(n));
    }
    if let Some((n, after)) = members {
        // The label itself is written too: an owed row is one row per entity, so a label that is
        // both owed whole and owed its members is one row, and this is where its own half is paid.
        apply_n(connection, *n, now)?;
        let id: Option<String> = connection
            .prepare_cached("SELECT id FROM entity WHERE n = ?1")?
            .query_row([n], |row| crate::id::get_id(row, 0))
            .optional()?;
        let now = match id {
            // A purged label: its members were queued when it went (`index::purge` is called
            // with the edges still there), so there is nothing to walk.
            None => None,
            Some(id) => {
                let mut piece = dependents_after(connection, &id, after, limit + 1)?;
                let finished = piece.len() <= limit;
                piece.truncate(limit);
                for member in &piece {
                    apply_id(connection, member, now)?;
                }
                if finished {
                    None
                } else {
                    piece.last().cloned()
                }
            }
        };
        settled.push(Settled::Members {
            n: *n,
            was: after.clone(),
            now,
        });
    }
    Ok(settled)
}

/// Clear what the index file wrote from the queue in `vault.db`. A row that was queued again in
/// the meantime is the same row, written once more by the next pass.
fn settle(connection: &Connection, settled: &[Settled]) -> Result<()> {
    let mut clear =
        connection.prepare_cached("DELETE FROM search_owed WHERE n = ?1 AND after IS NULL")?;
    let mut finish =
        connection.prepare_cached("DELETE FROM search_owed WHERE n = ?1 AND after = ?2")?;
    let mut advance = connection
        .prepare_cached("UPDATE search_owed SET after = ?3 WHERE n = ?1 AND after = ?2")?;
    for one in settled {
        match one {
            Settled::Whole(n) => {
                clear.execute([n])?;
            }
            Settled::Members { n, was, now: None } => {
                let was_bytes = crate::id::parse_id_bytes(was)?;
                finish.execute(rusqlite::params![n, was_bytes])?;
            }
            Settled::Members {
                n,
                was,
                now: Some(now),
            } => {
                let was_bytes = crate::id::parse_id_bytes(was)?;
                let now_bytes = crate::id::parse_id_bytes(now)?;
                advance.execute(rusqlite::params![n, was_bytes, now_bytes])?;
            }
        }
    }
    Ok(())
}

/// The index file's `index_state` row exists once the vault is founded: what this file is a copy
/// of. Written in the first transaction that writes the file, so a file with rows has one.
fn ensure_state(connection: &Connection) -> Result<()> {
    let exists: bool =
        connection.query_row("SELECT EXISTS (SELECT 1 FROM ix.index_state)", [], |row| {
            row.get(0)
        })?;
    if exists {
        return Ok(());
    }
    write_state(connection, 1, 0)?;
    projection::seed_catalog(connection)
}

fn write_state(connection: &Connection, ready: i64, built_through_n: i64) -> Result<()> {
    let row: Option<(String, i64)> = connection
        .query_row(
            "SELECT self_id, COALESCE(written_at, created_at) FROM vault",
            [],
            |row| Ok((crate::id::get_id(row, 0)?, row.get(1)?)),
        )
        .optional()?;
    if let Some((self_id, built_at_ms)) = row {
        let built_at = crate::clock::format_iso_ms(built_at_ms);
        connection
            .prepare_cached(
                "INSERT INTO ix.index_state (id, self_id, tokenizer, built_at, ready, built_through_n)
                 VALUES (1, ?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT (id) DO UPDATE SET
                   self_id = excluded.self_id,
                   tokenizer = excluded.tokenizer,
                   built_at = excluded.built_at,
                   ready = excluded.ready,
                   built_through_n = excluded.built_through_n",
            )?
            .execute(rusqlite::params![
                self_id,
                TOKENIZER_VERSION,
                built_at,
                ready,
                built_through_n,
            ])?;
    }
    Ok(())
}

/// What a purge does before it deletes the entity, because after it the `n` is not findable:
/// owe the index the entity's removal (its `search`, `search_entry`, `search_past`,
/// `search_past_doc` and `geo` rows go in the commit's own pass, by `n`).
///
/// # Errors
/// SQLite's refusal.
pub fn purge(connection: &Connection, id: &str) -> Result<()> {
    let id_bytes = crate::id::parse_id_bytes(id)?;
    let row: Option<(i64, String)> = connection
        .query_row(
            "SELECT n, kind FROM entity WHERE id = ?1",
            [id_bytes],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let Some((n, kind)) = row else {
        return Ok(());
    };
    if Kind::parse(&kind).is_some_and(|kind| SEARCHABLE.contains(&kind)) {
        queue(connection, n)?;
    }
    Ok(())
}

pub fn merge(connection: &Connection) -> Result<()> {
    in_tx(connection, |connection| {
        for table in ["search", "search_past", "search_gram"] {
            connection.execute(
                &format!("INSERT INTO {table}({table},rank) VALUES('merge',16)"),
                [],
            )?;
        }
        Ok(())
    })
}

fn forget_all(connection: &Connection, n: i64) -> Result<()> {
    projection::forget_parts(connection, n)?;
    erase::live(connection, n)?;
    erase::title(connection, n)?;
    projection::forget_words(connection, n)?;
    past::forget_entity(connection, n)?;
    connection
        .prepare_cached("DELETE FROM search_entry WHERE rowid=?1")?
        .execute([n])?;
    crate::alerts::forget(connection, n)?;
    geo::forget(connection, n)
}

/// One entity's row, as the index reads it.
struct Row {
    n: i64,
    id: String,
}

fn row_by(connection: &Connection, column: &str, key: impl rusqlite::ToSql) -> Result<Option<Row>> {
    Ok(connection
        .prepare_cached(&format!("SELECT n, id FROM entity WHERE {column} = ?1"))?
        .query_row([key], |row| {
            Ok(Row {
                n: row.get(0)?,
                id: crate::id::get_id(row, 1)?,
            })
        })
        .optional()?)
}

/// Write the index file's rows of the entity numbered `n`: what it says now, or nothing when it is
/// gone (a purge: its row is not there to name, but its number is never reused).
fn apply_n(connection: &Connection, n: i64, now: i64) -> Result<()> {
    match row_by(connection, "n", n)? {
        None => forget_all(connection, n)?,
        Some(row) => apply(connection, &row, now)?,
    }
    connection
        .prepare_cached("DELETE FROM temp.centraid_index_occurrence WHERE n=?1")?
        .execute([n])?;
    Ok(())
}

fn apply_id(connection: &Connection, id: &str, now: i64) -> Result<()> {
    let id_bytes = crate::id::parse_id_bytes(id)?;
    match row_by(connection, "id", id_bytes)? {
        None => Ok(()),
        Some(row) => apply(connection, &row, now),
    }
}

fn apply(connection: &Connection, row: &Row, now: i64) -> Result<()> {
    let entries = entries_for(connection, &[row.n])?;
    let Some(entry) = entries.first() else {
        forget_all(connection, row.n)?;
        return crate::alerts::sync(connection, row.n, now);
    };
    crate::alerts::sync(connection, row.n, now)?;
    geo::sync(connection, row.n, &row.id, entry.kind)?;
    projection::write(connection, entry)?;
    past::sync(connection, row.n, &row.id, entry.kind)
}

/// Whether a file's `index_state` says it is a complete copy of THIS vault under THIS tokenizer;
/// used by the opener to decide between trusting a file and founding it again.
///
/// `self_id` is the vault's own (`None` before it is founded: a file that names a vault then is
/// another's). A file whose `ready` is 0 (an interrupted rebuild) is never trusted as current.
#[must_use]
pub fn state_is_current(connection: &Connection, self_id: Option<&str>) -> bool {
    // The physical version stays at one as the pre-v0 baseline changes.
    let strict = connection.query_row(
        "SELECT min(strict) FROM pragma_table_list
          WHERE schema='main' AND type='table' AND name NOT GLOB 'sqlite_*'",
        [],
        |row| row.get::<_, bool>(0),
    );
    if !matches!(strict, Ok(true)) {
        return false;
    }
    let state: Option<(String, i64, i64)> = connection
        .query_row(
            "SELECT self_id, tokenizer, ready FROM index_state",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()
        .unwrap_or(None);
    match (state, self_id) {
        (Some((found, tokenizer, ready)), Some(own)) => {
            found == own && tokenizer == TOKENIZER_VERSION && ready == 1
        }
        (None, None) => true,
        _ => false,
    }
}

/// Which file is the vault's index file, given the vault's path: the one derived file that is
/// **never in a snapshot, in staging or in the dirty-range record** (a restore founds it again
/// and owes it every entity, [`owe_everything`]). The backup plane asks this of every path it
/// is about to send, keep or record.
#[must_use]
pub fn index_file_for(vault_path: &std::path::Path) -> std::path::PathBuf {
    vault_path.with_extension("index.db")
}

/// Whether `candidate` is the index file of the vault at `vault_path`, or one of its SQLite
/// sidecars (`-wal`, `-shm`, `-journal`, and the `.founding` side file its founding is built in).
#[must_use]
pub fn is_index_file(vault_path: &std::path::Path, candidate: &std::path::Path) -> bool {
    let index = index_file_for(vault_path);
    let Some(name) = candidate.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    let Some(base) = index.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    let candidate_parent = candidate
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(std::path::Path::new("."));
    let index_parent = index
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(std::path::Path::new("."));
    candidate_parent == index_parent
        && name.strip_prefix(base).is_some_and(|rest| {
            matches!(rest, "" | "-wal" | "-shm" | "-journal" | ".founding")
                || rest.starts_with(".founding-")
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn insert_note(vault: &crate::Vault, title: &str, body: &str) -> i64 {
        let id = vault.ids().next();
        let now = vault.clock().now_text();
        vault
            .commit(|tx| {
                tx.set_producer("test.index");
                tx.insert_entity(&id, Kind::Note, title, &now)?;
                let id_bytes = crate::id::parse_id_bytes(&id)?;
                tx.connection().execute(
                    "INSERT INTO note (id, body) VALUES (?1, ?2)",
                    rusqlite::params![id_bytes.as_slice(), body],
                )?;
                Ok(())
            })
            .expect("insert note");
        let id_bytes = crate::id::parse_id_bytes(&id).expect("id bytes");
        vault
            .read(|connection| {
                Ok(connection.query_row(
                    "SELECT n FROM entity WHERE id = ?1",
                    [id_bytes.as_slice()],
                    |row| row.get(0),
                )?)
            })
            .expect("note n")
    }

    fn search_hits(vault: &crate::Vault, term: &str) -> i64 {
        vault
            .read(|connection| {
                Ok(connection.query_row(
                    "SELECT count(*) FROM search WHERE search MATCH ?1",
                    [term],
                    |row| row.get(0),
                )?)
            })
            .expect("search")
    }

    #[test]
    fn a_bare_relative_vault_matches_its_index_and_sidecars() {
        let vault = std::path::Path::new("vault.db");
        assert!(is_index_file(
            vault,
            std::path::Path::new("./vault.index.db")
        ));
        assert!(is_index_file(
            vault,
            std::path::Path::new("./vault.index.db-wal")
        ));
        assert!(!is_index_file(
            vault,
            std::path::Path::new("./other.index.db")
        ));
    }

    /// The list a reader filters by and the function the index is written from
    /// are one fact: a kind is in `SEARCHABLE` exactly when `text_of` has an
    /// answer for it.
    #[test]
    fn the_searchable_kinds_are_the_kinds_text_of_answers_for() {
        let dir = tempfile::tempdir().expect("a directory");
        let vault = crate::Vault::create(dir.path().join("vault.db")).expect("a vault");
        vault
            .read(|connection| {
                for kind in Kind::ALL {
                    let answered = text_of(connection, "no-such-entity", kind)?.is_some();
                    assert_eq!(answered, SEARCHABLE.contains(&kind), "{}", kind.as_str());
                }
                Ok(())
            })
            .expect("reads");
    }

    #[test]
    fn interrupted_rebuild_resumes_and_reopen_completes_search_for_all_entities() {
        let dir = tempfile::tempdir().expect("a directory");
        let path = dir.path().join("vault.db");
        let vault = crate::Vault::create(&path).expect("a vault");
        vault.found("Test", "Owner").expect("founded");

        let tokens = [
            "albatross",
            "barracuda",
            "chameleon",
            "dragonfly",
            "edelweiss",
            "flamingox",
        ];
        let mut ns = Vec::new();
        for (i, token) in tokens.iter().enumerate() {
            ns.push(insert_note(
                &vault,
                &format!("Note {i}"),
                &format!("unique body {token}"),
            ));
        }
        let mid_n = ns[2];
        let max_n = *ns.last().expect("max n");
        let now = vault.clock().now_ms();

        {
            let connection = vault.connection();
            rebuild(&connection, now).expect("full rebuild");
            let (ready, built_through_n): (i64, i64) = connection
                .query_row(
                    "SELECT ready, built_through_n FROM ix.index_state WHERE id = 1",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .expect("index_state after rebuild");
            assert_eq!(ready, 1);
            assert!(built_through_n >= max_n);

            // Simulate an interrupted rebuild after `mid_n`.
            let tail = connection
                .prepare("SELECT rowid FROM search_entry WHERE rowid>?1 AND flags & 16=0")
                .expect("tail")
                .query_map([mid_n], |r| r.get::<_, i64>(0))
                .expect("tail query")
                .collect::<rusqlite::Result<Vec<_>>>()
                .expect("tail rows");
            for n in tail {
                erase::live(&connection, n).expect("erase tail");
                erase::title(&connection, n).expect("erase tail title");
            }
            connection
                .execute(
                    "DELETE FROM search_entry WHERE rowid > ?1 AND flags & 16=0",
                    [mid_n],
                )
                .expect("drop tail doc");
            connection
                .execute(
                    "UPDATE ix.index_state SET ready = 0, built_through_n = ?1 WHERE id = 1",
                    [mid_n],
                )
                .expect("mark interrupted");
        }

        // Tail entities are missing before resume.
        assert_eq!(search_hits(&vault, "albatross"), 1);
        assert_eq!(search_hits(&vault, "dragonfly"), 0);
        assert_eq!(search_hits(&vault, "flamingox"), 0);

        // `resume_rebuild` completes from `built_through_n` without re-inserting `<= mid_n`.
        {
            let connection = vault.connection();
            resume_rebuild(&connection, now).expect("resume rebuild");
            let (ready, built_through_n): (i64, i64) = connection
                .query_row(
                    "SELECT ready, built_through_n FROM ix.index_state WHERE id = 1",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .expect("index_state after resume");
            assert_eq!(ready, 1);
            assert!(built_through_n >= max_n);
            assert_eq!(owed(&connection).expect("owed"), 0);
        }
        for token in tokens {
            assert_eq!(search_hits(&vault, token), 1, "resumed search for {token}");
        }

        // Simulate an interrupted rebuild on disk and reopen: the partial index must not be
        // trusted as valid, and completing the owed queue restores search for all entities.
        {
            let connection = vault.connection();
            let tail = connection
                .prepare("SELECT rowid FROM search_entry WHERE rowid>?1 AND flags & 16=0")
                .expect("tail")
                .query_map([mid_n], |r| r.get::<_, i64>(0))
                .expect("tail query")
                .collect::<rusqlite::Result<Vec<_>>>()
                .expect("tail rows");
            for n in tail {
                erase::live(&connection, n).expect("erase tail");
                erase::title(&connection, n).expect("erase tail title");
            }
            connection
                .execute(
                    "DELETE FROM search_entry WHERE rowid > ?1 AND flags & 16=0",
                    [mid_n],
                )
                .expect("drop tail doc");
            connection
                .execute(
                    "UPDATE ix.index_state SET ready = 0, built_through_n = ?1 WHERE id = 1",
                    [mid_n],
                )
                .expect("mark interrupted");
        }
        let own_id = vault.self_id().expect("self_id");
        vault.finish().expect("close vault");

        {
            let raw_index = Connection::open(index_file_for(&path)).expect("open index");
            assert!(
                !state_is_current(&raw_index, own_id.as_deref()),
                "ready = 0 must not be treated as current"
            );
        }

        let reopened = crate::Vault::open(&path).expect("reopen vault");
        {
            let connection = reopened.connection();
            assert!(
                owed_count(&connection).expect("owed") > 0,
                "reopen must not trust an interrupted rebuild"
            );
            while drain_batch(&connection, OWED_BATCH, now).expect("drain") > 0 {}
            let ready: i64 = connection
                .query_row("SELECT ready FROM ix.index_state WHERE id = 1", [], |row| {
                    row.get(0)
                })
                .expect("ready after reopen drain");
            assert_eq!(ready, 1);
        }
        for token in tokens {
            assert_eq!(
                search_hits(&reopened, token),
                1,
                "reopened search for {token}"
            );
        }
    }
}

#[cfg(test)]
mod year_three;
