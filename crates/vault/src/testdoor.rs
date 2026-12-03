//! THE TEST DOOR over a vault's own tables — questions a test asks about a
//! copy of a vault, in the crate that owns the schema (#1025 S5).
//!
//! ## Why it exists
//!
//! `sql-confinement` (`cargo xtask rules`) refuses SQL outside
//! `crates/{ontology,vault,seat,search}` and `crates/apps/kit`, and the refusal
//! is the point: a query written somewhere else is a crate reaching past its
//! layer, and a test is not an exemption — a test that hand-writes
//! `SELECT … FROM entity` is a second, unversioned opinion about a schema
//! this crate owns, and it goes stale the first time a column moves.
//!
//! S1–S4 built the seat's end-to-end tests with the statements inline and the
//! rule went red. These are those questions, moved here and **named for the
//! question rather than for the SQL**, so the call site reads as the assertion
//! it is: `assert_eq!(vault_rows(connection), 1)` says what
//! `query_row("SELECT COUNT(*) FROM vault", …)` only implied.
//!
//! ## Why a plain `pub mod` and not a cargo feature
//!
//! `crates/apps/kit/src/testdoor.rs` is the precedent and it is an ungated
//! `pub mod`. A feature would not do what it looks like it does here: cargo
//! unifies features across a package's normal and dev dependencies in one
//! build, so a `testdoor` feature switched on by `crates/centraid`'s
//! dev-dependency would be switched on for its ordinary dependency too — the
//! module would be in the shipped binary anyway and the gate would be
//! decoration. What keeps this out of the product is that nothing in the
//! product calls it, which is a fact `cargo xtask` can check and a feature flag
//! cannot.
//!
//! ## What it is not
//!
//! It applies no access decision, resolves no entity and compiles no row
//! filter: it is the OWNER'S view of a file, which is what a test comparing two
//! copies of a vault wants. A door that decides what a caller may see is
//! `crate::page`'s.

use rusqlite::Connection;

/// How many `vault` rows a file holds: one once it is founded.
///
/// A file with no such table answers **0** rather than failing: "this is not a
/// vault" and "this vault is not founded" are the same answer to this question,
/// and a test asserting `== 1` refuses both.
#[must_use]
pub fn vault_rows(connection: &Connection) -> i64 {
    connection
        .query_row("SELECT COUNT(*) FROM vault", [], |row| row.get(0))
        .unwrap_or(0)
}

/// Every person, as `(id, name)`, in name order.
#[must_use]
pub fn people(connection: &Connection) -> Vec<(String, String)> {
    pairs(
        connection,
        "SELECT id, title FROM entity WHERE kind = 'person' ORDER BY title, id",
    )
}

/// How many people carry this name.
#[must_use]
pub fn people_named(connection: &Connection, name: &str) -> i64 {
    connection
        .query_row(
            "SELECT COUNT(*) FROM entity WHERE kind = 'person' AND title = ?1",
            [name],
            |row| row.get(0),
        )
        .unwrap_or(0)
}

/// Every note's title, in title order.
#[must_use]
pub fn note_titles(connection: &Connection) -> Vec<String> {
    pairs(
        connection,
        "SELECT title, id FROM entity WHERE kind = 'note' ORDER BY title, id",
    )
    .into_iter()
    .map(|(title, _)| title)
    .collect()
}

/// How many live (not trashed) entities carry this title.
#[must_use]
pub fn live_entities_titled(connection: &Connection, title: &str) -> i64 {
    connection
        .query_row(
            "SELECT COUNT(*) FROM entity WHERE title = ?1 AND deleted_at IS NULL",
            [title],
            |row| row.get(0),
        )
        .unwrap_or(0)
}

/// Add `count` notes titled `"{prefix} 1"` … `"{prefix} {count}"` in one stroke, for a test of a
/// result set larger than a page.
///
/// # Errors
/// SQLite's refusal to write.
pub fn add_numbered_notes(
    connection: &Connection,
    prefix: &str,
    count: usize,
) -> rusqlite::Result<()> {
    connection.execute(
        "WITH RECURSIVE i(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM i WHERE x < ?2) \
         INSERT INTO entity(id,kind,title,created_at,updated_at) \
         SELECT unhex(printf('%032x',x)),'note',printf('%s %d',?1,x),1,1 FROM i",
        rusqlite::params![prefix, count as i64],
    )?;
    connection.execute(
        "INSERT INTO note(id) SELECT id FROM entity WHERE kind = 'note' AND title LIKE ?1 || ' %'",
        [prefix],
    )?;
    Ok(())
}

/// How many rows a table holds. `table` is a name from the schema, never a member's word.
#[must_use]
pub fn table_rows(connection: &Connection, table: &str) -> usize {
    connection
        .query_row(&format!("SELECT COUNT(*) FROM \"{table}\""), [], |row| {
            row.get::<_, i64>(0)
        })
        .map_or(0, |n| usize::try_from(n).unwrap_or(0))
}

/// The name of every live person with no birthday, in name order.
#[must_use]
pub fn people_without_birthday(connection: &Connection) -> Vec<String> {
    pairs(
        connection,
        "SELECT e.title, e.id FROM person p JOIN entity e ON e.id = p.id \
         WHERE e.deleted_at IS NULL \
           AND NOT EXISTS (SELECT 1 FROM person_date d WHERE d.person_id = p.id AND d.kind = 'birthday') \
         ORDER BY 1",
    )
    .into_iter()
    .map(|(title, _)| title)
    .collect()
}

/// When every event starts, as stored.
#[must_use]
pub fn event_starts(connection: &Connection) -> Vec<String> {
    pairs(connection, "SELECT starts, id FROM event")
        .into_iter()
        .map(|(starts, _)| starts)
        .collect()
}

/// Every Locker password field as `(field id, sealed value)`.
#[must_use]
pub fn sealed_passwords(connection: &Connection) -> Vec<(String, String)> {
    pairs(
        connection,
        "SELECT id, value_sealed FROM locker_item_field WHERE field_key = 'password'",
    )
}

/// The id of every photo.
#[must_use]
pub fn photo_ids(connection: &Connection) -> Vec<String> {
    pairs(connection, "SELECT id, id FROM photo")
        .into_iter()
        .map(|(id, _)| id)
        .collect()
}

/// The calendar a founded vault starts with, as `(id, name)`.
#[must_use]
pub fn the_founded_calendar(connection: &Connection) -> Option<(String, String)> {
    pairs(
        connection,
        "SELECT id, title FROM entity WHERE kind = 'calendar' ORDER BY n LIMIT 1",
    )
    .into_iter()
    .next()
}

/// The variant of every derivative a file holds, in variant order.
#[must_use]
pub fn derivative_variants(connection: &Connection) -> Vec<String> {
    pairs(
        connection,
        "SELECT variant, blob FROM derivative ORDER BY variant, blob",
    )
    .into_iter()
    .map(|(variant, _)| variant)
    .collect()
}

/// Forget every derivative a file holds, so a sweep has something to do.
/// Returns how many it forgot.
#[must_use]
pub fn forget_derivatives(connection: &Connection) -> usize {
    connection
        .execute("DELETE FROM derivative", [])
        .unwrap_or(0)
}

/// How many entities carry this id: one while it is there, none once purged.
#[must_use]
pub fn entity_rows(connection: &Connection, id: &str) -> i64 {
    let Some(id_bytes) = crate::id::try_parse_id_bytes(id) else {
        return 0;
    };
    connection
        .query_row(
            "SELECT COUNT(*) FROM entity WHERE id = ?1",
            [id_bytes],
            |row| row.get(0),
        )
        .unwrap_or(0)
}

/// A note in the trash whose window ran out long ago (`overdue`), or one whose
/// window ends in the year 9999, for a test of the launch pass that must not
/// hand-write SQL.
///
/// # Errors
/// The commit's own.
pub fn add_trashed_note(vault: &crate::Vault, id: &str, overdue: bool) -> crate::Result<()> {
    let id_bytes = crate::id::parse_id_bytes(id)?;
    let deleted_ms = crate::clock::parse_iso_ms("2020-01-02T00:00:00.000Z").unwrap_or(0);
    let purge_ms = if overdue {
        crate::clock::parse_iso_ms("2020-02-01T00:00:00.000Z").unwrap_or(0)
    } else {
        crate::clock::parse_iso_ms("9999-12-31T00:00:00.000Z").unwrap_or(0)
    };
    vault.commit(|tx| {
        tx.insert_entity(id, crate::model::Kind::Note, id, "2020-01-01T00:00:00.000Z")?;
        tx.connection().execute(
            "INSERT INTO note (id, body) VALUES (?1, 'words')",
            [id_bytes],
        )?;
        tx.connection().execute(
            "UPDATE entity SET deleted_at = ?2, purge_at = ?3
              WHERE id = ?1",
            rusqlite::params![id_bytes, deleted_ms, purge_ms],
        )?;
        Ok(())
    })?;
    Ok(())
}

/// An album that holds the first `members` live photographs (by arrival), written in one commit:
/// the label a measurement trashes. Returns how many photographs it holds.
///
/// # Errors
/// The commit's.
pub fn add_album_of_photos(vault: &crate::Vault, id: &str, members: usize) -> crate::Result<usize> {
    let id_bytes = crate::id::parse_id_bytes(id)?;
    let created_ms = crate::clock::parse_iso_ms("2020-01-01T00:00:00.000Z").unwrap_or(0);
    let limit = i64::try_from(members).unwrap_or(i64::MAX);
    Ok(vault
        .commit(|tx| {
            tx.insert_entity(
                id,
                crate::model::Kind::Album,
                id,
                "2020-01-01T00:00:00.000Z",
            )?;
            tx.connection().execute(
                "INSERT INTO container (id, kind) VALUES (?1, 'album')",
                [id_bytes],
            )?;
            Ok(tx.connection().execute(
                "INSERT INTO edge (from_id, rel, to_id, created_at)
                 SELECT ?1, 'contains', id, ?3 FROM entity
                  WHERE kind = 'photo' AND deleted_at IS NULL ORDER BY n LIMIT ?2",
                rusqlite::params![id_bytes, limit, created_ms],
            )?)
        })?
        .value)
}

/// The first `count` live photographs, in the trash and past their `purge_at`: the trash a launch
/// pass finds after a long holiday. Returns how many it moved.
///
/// # Errors
/// The commit's.
pub fn trash_photos_overdue(vault: &crate::Vault, count: usize) -> crate::Result<usize> {
    let deleted_ms = crate::clock::parse_iso_ms("2020-01-02T00:00:00.000Z").unwrap_or(0);
    let purge_ms = crate::clock::parse_iso_ms("2020-02-01T00:00:00.000Z").unwrap_or(0);
    let limit = i64::try_from(count).unwrap_or(i64::MAX);
    Ok(vault
        .commit(|tx| {
            Ok(tx.connection().execute(
                "UPDATE entity SET deleted_at = ?2,
                                   purge_at = ?3
                  WHERE id IN (SELECT id FROM entity WHERE kind = 'photo' AND deleted_at IS NULL
                                ORDER BY n LIMIT ?1)",
                rusqlite::params![limit, deleted_ms, purge_ms],
            )?)
        })?
        .value)
}

fn cell_as_string(row: &rusqlite::Row<'_>, idx: usize) -> rusqlite::Result<String> {
    match row.get_ref(idx)? {
        rusqlite::types::ValueRef::Text(b) => Ok(String::from_utf8_lossy(b).into_owned()),
        rusqlite::types::ValueRef::Blob(b) if b.len() == 16 => crate::id::format_id_bytes(b)
            .map_err(|e| {
                rusqlite::Error::FromSqlConversionFailure(
                    idx,
                    rusqlite::types::Type::Blob,
                    Box::new(e),
                )
            }),
        rusqlite::types::ValueRef::Blob(b) => Ok(crate::blob::encode_hash(b)),
        other => Err(rusqlite::Error::InvalidColumnType(
            idx,
            String::new(),
            other.data_type(),
        )),
    }
}

fn pairs(connection: &Connection, sql: &str) -> Vec<(String, String)> {
    let Ok(mut statement) = connection.prepare(sql) else {
        return Vec::new();
    };
    statement
        .query_map([], |row| {
            Ok((cell_as_string(row, 0)?, cell_as_string(row, 1)?))
        })
        .map(|rows| rows.filter_map(std::result::Result::ok).collect())
        .unwrap_or_default()
}

/// EVERY ROW OF THE TABLES `include` NAMES, AS TEXT, one line a row: `table|cell|cell|…`. Blobs are
/// read as lossy text. The question a test asks to prove a value is in no stored place (a planted
/// secret in the thread, an action key or the index, #1135): search the answer for it.
///
/// # Errors
/// The connection's.
pub fn text_of_tables(
    connection: &Connection,
    include: &dyn Fn(&str) -> bool,
) -> rusqlite::Result<String> {
    use rusqlite::types::ValueRef;
    let mut names =
        connection.prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")?;
    let names: Vec<String> = names
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut out = String::new();
    for name in names.iter().filter(|name| include(name)) {
        let mut statement = connection.prepare(&format!("SELECT * FROM \"{name}\""))?;
        let columns = statement.column_count();
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            out.push_str(name);
            for index in 0..columns {
                out.push('|');
                match row.get_ref(index)? {
                    ValueRef::Text(text) | ValueRef::Blob(text) => {
                        out.push_str(&String::from_utf8_lossy(text));
                    }
                    other => out.push_str(&format!("{other:?}")),
                }
            }
            out.push('\n');
        }
    }
    Ok(out)
}

/// Make a founded, closed vault file one this build refuses as the model before #1135: stamp it with
/// that model's `application_id` ([`crate::format::EARLIER_APPLICATION_ID`]). For a test of what
/// crosses the ABI when `Vault::open` says no (#1146).
///
/// # Errors
/// SQLite's refusal to open or write the file.
pub fn stamp_earlier_model(path: &std::path::Path) -> rusqlite::Result<()> {
    let connection = Connection::open(path)?;
    // R5: no connection to the vault file checkpoints on its own, a closed one's included.
    connection.pragma_update(None, "wal_autocheckpoint", 0)?;
    connection.pragma_update(
        None,
        "application_id",
        crate::format::EARLIER_APPLICATION_ID,
    )
}

/// Move every committed page of a closed vault into its main file, so a test that overwrites a page
/// of the file damages content and not a log that would be replayed over it.
///
/// # Errors
/// SQLite's refusal to open or checkpoint the file.
pub fn checkpoint_into_main_file(path: &std::path::Path) -> rusqlite::Result<()> {
    Connection::open(path)?.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
}

/// Make a founded, closed vault file one this build refuses for its tables: add one the baseline
/// does not have.
///
/// # Errors
/// SQLite's refusal to open or write the file.
pub fn add_stray_table(path: &std::path::Path) -> rusqlite::Result<()> {
    Connection::open(path)?.execute_batch("CREATE TABLE stray (x TEXT)")
}

// The statements the plan test checks it can read a plan of (#1191); `testdoor.rs` is not swept as product.
/// A read with nothing to seek by: the plan test must report it as a scan of `edge`.
pub const CANARY_SCAN: &str = "SELECT from_id FROM edge WHERE created_at = 'x'";
/// A walk of an ordered index: the plan test must name `edge_order` and report no scan.
pub const CANARY_WALK: &str = "SELECT position FROM edge WHERE from_id = 'a' AND rel = 'contains'
                    AND position IS NOT NULL ORDER BY position DESC LIMIT 1";
/// A seek by key: the plan test must report no scan.
pub const CANARY_SEEK: &str = "SELECT id FROM entity WHERE id = 'a'";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Vault;

    #[test]
    fn a_founded_vault_answers_the_questions_a_test_asks() {
        let dir = tempfile::tempdir().expect("a directory");
        let vault = Vault::create(dir.path().join("vault.db")).expect("a vault");
        assert_eq!(
            vault
                .read(|connection| Ok(vault_rows(connection)))
                .expect("reads"),
            0
        );
        vault.found("Household", "Ada").expect("founds");
        vault
            .read(|connection| {
                assert_eq!(vault_rows(connection), 1);
                assert_eq!(people(connection).len(), 1);
                assert_eq!(people_named(connection, "Ada"), 1);
                assert_eq!(
                    the_founded_calendar(connection).map(|(_, name)| name),
                    Some("Calendar".to_owned())
                );
                assert!(note_titles(connection).is_empty());
                assert!(derivative_variants(connection).is_empty());
                Ok(())
            })
            .expect("reads");
    }
}
