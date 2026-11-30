//! WHAT AN ITEM SAID BEFORE: the earlier versions' typed text, in `search_past` (#1185).
//!
//! The owner's ruling is that every field a member typed is findable and that note history has
//! no exemption. A kept `revision` holds the entity's state before a commit changed it, so the
//! words a member replaced are still in the vault, and this module puts the typed ones in the
//! index beside the words the item holds now.
//!
//! ## The rows
//!
//! One `search_past_doc` row and matching `search_past` row per kept version whose typed text is
//! not empty, sharing an auto-assigned 64-bit `rowid`: `search_past_doc` holds `(entity_n,
//! revision_seq, title, body)` so there is no bit-packing overflow cliff and snippet rendering
//! reads one row without re-parsing revision JSON. The FTS index is contentless, so a row is
//! written once, when the version is born, and never rewritten; it goes with the entity's trash or
//! purge ([`forget_entity`]).
//!
//! ## What a row holds, and what it does not
//!
//! The typed text of the state ([`EARLIER_COLUMNS`], the same columns the census in
//! `tests/commitments.rs` reaches as `Own` for the live row), the entity's title in the title
//! column, and a note's words from the revision's `body` cell. **A value is indexed where it
//! first appears.** A version holds a table's text only when that table's state differs from the
//! version before it (and its title only when the title does), and a note's `body` cell is
//! already kept only when the commit changed the words (`history::keep`), so an item edited a
//! hundred times in one field carries each distinct value once and not a hundred copies. What a
//! version leaves out is in the version that introduced it or, for what the item still says, in
//! the live row.
//!
//! The text is the item's own. The words that LABEL it (its tags, notebook, calendar) are the
//! live item's, not something that was typed into an earlier version, so a row never holds one.
//!
//! **Only a kind with an Earlier versions page has past rows** ([`EARLIER_KINDS`]): the hit
//! opens that page, where the words can be read. A Locker item has past rows for plain fields;
//! sealed cells remain masked in history and are excluded from text indexing.
//!
//! ## What a reader may ask
//!
//! The door asks `search_past` only for an item that does not match what it says now, and says
//! so on the row ("In an earlier version"): an item that matches both is the live item once.

use rusqlite::{Connection, OptionalExtension};
use serde_json::Value as Json;

use crate::error::{Result, VaultError};
use crate::model::Kind;

/// The typed text of an earlier state, by table: a kind's own columns and its children's. Each
/// is a column of the live census (`Reach::Own`), which a test holds.
pub const EARLIER_COLUMNS: &[(&str, &[&str])] = &[
    (
        "person",
        &[
            "given", "family", "phonetic", "nickname", "role", "org", "met",
        ],
    ),
    ("person_date", &["label"]),
    ("contact_point", &["value", "label"]),
    ("place", &["address", "locality"]),
    ("txn", &["memo"]),
    ("txn_split", &["memo"]),
    ("event", &["description", "url"]),
    // Guest names and addresses belong to their event. They are ordinary text, but still pass the
    // common ciphertext-prefix gate in `plain` before tokenisation.
    ("event_guest", &["name", "address"]),
    ("task", &["description", "url"]),
    // A Locker item's PLAIN fields and a passkey's site (K3): never `value_sealed`, `private_key`
    // or any `lk1:` value ([`plain`]).
    ("locker_item_field", &["value_text"]),
    ("locker_item_passkey", &["rp_id"]),
];

/// The kinds that have past rows: the ones with an Earlier versions page to open, where the
/// words a hit matched can be read (note, event, task, person, document, photo, transaction,
/// activity: a workout's page is Health's). A container, a chat thread or a place keeps
/// versions, but no screen lists them, and a hit that opens an item whose past cannot be seen
/// would be a hit the member cannot check. Locker item's plain fields have Earlier versions rows;
/// sealed cells are masked and excluded from this index.
///
/// An activity has no typed text column of its own (its kind, its place and its times are
/// concepts, links and instants, and a workout's measures are numbers), so its past row holds
/// the title the member gave it, and [`EARLIER_COLUMNS`] has no line for it.
pub const EARLIER_KINDS: [Kind; 10] = [
    Kind::Note,
    Kind::Event,
    Kind::Task,
    Kind::Person,
    Kind::Document,
    Kind::Photo,
    Kind::Txn,
    Kind::Workout,
    Kind::Touch,
    Kind::LockerItem,
];

fn has_past(kind: Kind) -> bool {
    EARLIER_KINDS.contains(&kind)
}

/// The title and the text of one version, with only what it introduced: `older` is the version
/// before it, `None` for the first.
#[must_use]
pub fn version_text(state: &Json, older: Option<&Json>, body: Option<&str>) -> (String, String) {
    let title_of = |state: &Json| {
        state
            .pointer("/entity/title")
            .and_then(Json::as_str)
            .map(str::to_owned)
    };
    let title = title_of(state)
        .filter(|title| older.is_none_or(|older| title_of(older).as_ref() != Some(title)))
        .unwrap_or_default();
    let mut lines: Vec<&str> = Vec::new();
    for (table, columns) in EARLIER_COLUMNS {
        let Some(part) = state.get(table) else {
            continue;
        };
        if older.and_then(|older| older.get(table)) == Some(part) {
            continue;
        }
        let rows: Vec<&Json> = match part {
            Json::Array(rows) => rows.iter().collect(),
            row => vec![row],
        };
        for row in rows {
            for column in *columns {
                if let Some(text) = row.get(column).and_then(Json::as_str)
                    && !text.trim().is_empty()
                    && plain(text)
                {
                    lines.push(text);
                }
            }
        }
    }
    if let Some(body) = body.filter(|body| !body.trim().is_empty()) {
        lines.push(body);
    }
    (title, lines.join("\n"))
}

/// Whether a value may be tokenised: never a Locker ciphertext, wherever one turns up (a sealed
/// cell kept in a state is `lk1:` text, and no plain column holds one).
pub(super) fn plain(value: &str) -> bool {
    !value.starts_with(crate::custody::locker_key::LOCKER_CIPHERTEXT_PREFIX)
}

fn parse(text: &str) -> Result<Json> {
    serde_json::from_str(text).map_err(|source| VaultError::Json {
        context: "a revision's state as the index reads it".to_owned(),
        source,
    })
}

fn write(connection: &Connection, n: i64, seq: i64, title: &str, body: &str) -> Result<()> {
    if title.trim().is_empty() && body.trim().is_empty() {
        return Ok(());
    }
    let rowid: i64 = connection
        .prepare_cached(
            "INSERT INTO search_past_doc (entity_n, revision_seq, title, body)
             VALUES (?1, ?2, ?3, ?4)
             RETURNING rowid",
        )?
        .query_row(rusqlite::params![n, seq, title, body], |row| row.get(0))?;
    connection
        .prepare_cached("INSERT INTO search_past (rowid, title, body) VALUES (?1, ?2, ?3)")?
        .execute(rusqlite::params![rowid, title, body])?;
    Ok(())
}

/// A version was just kept (`history::keep`, in the commit that replaced it): owe the entity to
/// the index file, whose pass writes the version's row ([`sync`]). The commit that kept a version
/// changed the entity, so it is queued already; this is the same row, and says so at the place
/// the version is born.
///
/// # Errors
/// SQLite's refusal.
pub(crate) fn version_kept(
    connection: &Connection,
    id: &str,
    _seq: i64,
    _state: &Json,
    _body: Option<&str>,
) -> Result<()> {
    super::queue_id(connection, id)
}

/// The newest version of an entity that has a row.
fn newest_present(connection: &Connection, n: i64) -> Result<Option<i64>> {
    Ok(connection
        .prepare_cached(
            "SELECT revision_seq FROM search_past_doc
              WHERE entity_n = ?1
              ORDER BY revision_seq DESC
              LIMIT 1",
        )?
        .query_row([n], |row| row.get(0))
        .optional()?)
}

/// THE ROWS OF A LIVE ENTITY ARE THERE: every version after the newest one that has a row is
/// written (all of them for an entity with none: it came out of the trash, or the index was
/// thrown away). Work is the versions since the last pass, plus the one before them.
///
/// A version's row names the words that version introduced, so it never changes once written, and
/// the rows are exactly the rows a rebuild writes.
///
/// # Errors
/// SQLite's refusal.
pub(super) fn sync(connection: &Connection, n: i64, id: &str, kind: Kind) -> Result<()> {
    if !has_past(kind) {
        return Ok(());
    }
    let last = newest_present(connection, n)?;
    let mut statement = connection.prepare_cached(
        "SELECT seq, state, body FROM revision WHERE entity_id = ?1 AND seq >= ?2 ORDER BY seq",
    )?;
    let id_bytes = crate::id::parse_id_bytes(id)?;
    let rows = statement
        .query_map(rusqlite::params![id_bytes, last.unwrap_or(1)], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut older: Option<Json> = None;
    for (seq, state, body) in rows {
        let state = parse(&state)?;
        if last.is_none_or(|last| seq > last) {
            let (title, text) = version_text(&state, older.as_ref(), body.as_deref());
            write(connection, n, seq, &title, &text)?;
        }
        older = Some(state);
    }
    Ok(())
}

/// Populate `search_past` and `search_past_doc` for every live entity with kept revisions in one
/// ordered scan.
pub(super) fn rebuild_all(connection: &Connection) -> Result<()> {
    let mut statement = connection.prepare_cached(
        "SELECT e.n, r.seq, r.state, r.body
           FROM revision r
           JOIN entity e ON e.id = r.entity_id
          WHERE e.deleted_at IS NULL
            AND e.kind IN ('note', 'event', 'task', 'person', 'document', 'photo', 'txn', 'workout', 'touch', 'locker_item')
          ORDER BY e.n, r.seq",
    )?;
    let mut rows = statement.query([])?;
    let mut current_n: Option<i64> = None;
    let mut older: Option<Json> = None;
    while let Some(row) = rows.next()? {
        let n: i64 = row.get(0)?;
        let seq: i64 = row.get(1)?;
        let state_text: String = row.get(2)?;
        let body: Option<String> = row.get(3)?;
        if current_n != Some(n) {
            current_n = Some(n);
            older = None;
        }
        let state = parse(&state_text)?;
        let (title, text) = version_text(&state, older.as_ref(), body.as_deref());
        write(connection, n, seq, &title, &text)?;
        older = Some(state);
    }
    Ok(())
}

/// Every row of an entity leaves the index (it went to the trash, or is being purged).
///
/// # Errors
/// SQLite's refusal.
pub(crate) fn forget_entity(connection: &Connection, n: i64) -> Result<()> {
    let rowids: Vec<i64> = connection
        .prepare_cached("SELECT rowid FROM search_past_doc WHERE entity_n = ?1")?
        .query_map([n], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut drop_fts = connection.prepare_cached("DELETE FROM search_past WHERE rowid = ?1")?;
    for rowid in rowids {
        drop_fts.execute([rowid])?;
    }
    connection
        .prepare_cached("DELETE FROM search_past_doc WHERE entity_n = ?1")?
        .execute([n])?;
    Ok(())
}

/// The text each earlier version of an item indexes, newest first, read directly from
/// `ix.search_past_doc`. Plain Locker fields are included; sealed cells are never stored.
///
/// # Errors
/// SQLite's refusal.
pub fn earlier_texts(connection: &Connection, id: &str) -> Result<Vec<String>> {
    let id_bytes = crate::id::parse_id_bytes(id)?;
    let mut statement = connection.prepare_cached(
        "SELECT d.title, d.body
           FROM ix.search_past_doc d
           JOIN entity e ON e.n = d.entity_n
          WHERE e.id = ?1
          ORDER BY d.revision_seq DESC",
    )?;
    let rows = statement
        .query_map([id_bytes], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows
        .into_iter()
        .map(|(title, body)| format!("{title}\n{body}"))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_past_doc_handles_revision_seq_above_24_bits() {
        let dir = centraid_ontology::scratch::scratch_dir();
        std::fs::create_dir_all(&dir).expect("a scratch directory");
        let vault = crate::Vault::create(dir.join("vault.db")).expect("a vault");
        vault.found("Test", "Test Owner").expect("founded");
        let id = crate::test_ids::uuid(99);
        let id_bytes = crate::id::parse_id_bytes(&id).expect("id bytes");
        vault
            .commit(|tx| {
                tx.insert_entity(&id, Kind::Note, "Current", "2026-03-01T09:00:00.000Z")?;
                tx.connection()
                    .execute("INSERT INTO note (id, body) VALUES (?1, 'now')", [id_bytes])?;
                Ok(())
            })
            .expect("commits");

        let large_seq: i64 = (1_i64 << 24) + 42;
        vault
            .commit(|tx| {
                let n: i64 = tx.connection().query_row(
                    "SELECT n FROM entity WHERE id = ?1",
                    [id_bytes],
                    |row| row.get(0),
                )?;
                write(tx.connection(), n, large_seq, "OldTitle", "quokka_past")?;
                assert_eq!(newest_present(tx.connection(), n)?, Some(large_seq));
                let found: i64 = tx.connection().query_row(
                    "SELECT count(*) FROM search_past t
                       JOIN search_past_doc d ON d.rowid = t.rowid
                      WHERE search_past MATCH '\"quokka_past\"'
                        AND d.entity_n = ?1 AND d.revision_seq = ?2",
                    rusqlite::params![n, large_seq],
                    |row| row.get(0),
                )?;
                assert_eq!(found, 1);
                let texts = earlier_texts(tx.connection(), &id)?;
                assert_eq!(texts, vec!["OldTitle\nquokka_past".to_owned()]);
                forget_entity(tx.connection(), n)?;
                assert_eq!(newest_present(tx.connection(), n)?, None);
                Ok(())
            })
            .expect("writes and cleans up");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
