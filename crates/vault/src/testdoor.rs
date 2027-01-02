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

pub fn seed_people(
    vault: &crate::Vault,
    people: &[(String, Option<&str>)],
) -> crate::Result<Vec<String>> {
    let mut ids = Vec::with_capacity(people.len());
    vault.commit(|tx| {
        let db = tx.connection();
        let mut entity = db.prepare(
            "INSERT INTO entity(id, kind, title, created_at, updated_at)
             VALUES (?1, 'person', ?2, 1, 1)",
        )?;
        let mut person = db.prepare("INSERT INTO person(id) VALUES (?1)")?;
        let mut birthday = db.prepare(
            "INSERT INTO person_date(id, person_id, kind, date) VALUES (?1, ?1, 'birthday', ?2)",
        )?;
        for (index, (title, date)) in people.iter().enumerate() {
            let id = (index as u128 + 1).to_be_bytes();
            entity.execute(rusqlite::params![id, title])?;
            person.execute([id])?;
            if let Some(date) = date {
                birthday.execute(rusqlite::params![id, date])?;
            }
            ids.push(crate::id::format_id_bytes(&id)?);
        }
        Ok(())
    })?;
    Ok(ids)
}

/// Open a pre-founded template schema copy in test mode (`synchronous = OFF`, zero `fsync`),
/// skipping DDL execution and initial index rebuild.
pub fn open_template_copy(
    path: impl AsRef<std::path::Path>,
    clock: Box<dyn crate::Clock>,
    ids: Box<dyn crate::Ids>,
) -> crate::Result<crate::Vault> {
    crate::Vault::open_template_copy(path, clock, ids)
}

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
        "INSERT INTO note(id, sort_title) SELECT id, title FROM entity WHERE kind = 'note' AND title LIKE ?1 || ' %'",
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

/// People interactions in the demo, excluding workouts from the same table.
#[must_use]
pub fn touch_rows(connection: &Connection) -> i64 {
    connection
        .query_row(
            "SELECT count(*) FROM activity WHERE kind = 'touch'",
            [],
            |row| row.get(0),
        )
        .expect("count People interactions")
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
                "INSERT INTO grouping (id, kind) VALUES (?1, 'album')",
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

pub fn seed_backup_notes(
    vault: &crate::Vault,
    rows: usize,
    body_bytes: usize,
) -> crate::Result<()> {
    if body_bytes > crate::commands::note::BODY_BUDGET_BYTES || !body_bytes.is_multiple_of(2) {
        return Err(crate::error::VaultError::Invariant {
            context: "the backup fixture uses valid note body sizes".into(),
        });
    }
    for first in (0..rows).step_by(128) {
        let now = vault.clock().now_text();
        vault.commit(|tx| {
            for index in first..rows.min(first + 128) {
                let id = vault.ids().next();
                let title = format!("Volume {index:05}");
                let mut raw = vec![0; body_bytes / 2];
                blake3::Hasher::new()
                    .update(&(index as u64).to_be_bytes())
                    .finalize_xof()
                    .fill(&mut raw);
                tx.insert_entity(&id, crate::model::Kind::Note, &title, &now)?;
                tx.connection().execute(
                    "INSERT INTO note(id,body,format,sort_title) VALUES(?1,?2,'plain',?3)",
                    rusqlite::params![crate::id::parse_id_bytes(&id)?, hex::encode(raw), title],
                )?;
            }
            Ok(())
        })?;
    }
    Ok(())
}

pub fn backup_note_digest(vault: &crate::Vault) -> crate::Result<(u64, u64, [u8; 32])> {
    vault.read(|connection| {
        let mut statement=connection.prepare("SELECT n.id,n.body FROM note n JOIN entity e ON e.id=n.id WHERE e.title LIKE 'Volume %' ORDER BY n.id")?;
        let mut rows=statement.query([])?;
        let (mut count,mut bytes,mut hasher)=(0_u64,0_u64,blake3::Hasher::new());
        while let Some(row)=rows.next()? {
            let id:Vec<u8>=row.get(0)?;
            let body:String=row.get(1)?;
            hasher.update(&id); hasher.update(body.as_bytes());
            count+=1; bytes+=body.len() as u64;
        }
        Ok((count,bytes,*hasher.finalize().as_bytes()))
    })
}

pub fn seed_backup_blobs(vault: &crate::Vault, count: u32) -> crate::Result<()> {
    for first in (0..count).step_by(128) {
        let now = vault.clock().now_text();
        vault.commit(|tx| {
            for index in first..count.min(first + 128) {
                let content = index.to_be_bytes();
                let hash = crate::blob::content_digest(&content);
                crate::blob::stage(tx.connection(), &hash, content.len() as i64)?;
                let id = vault.ids().next();
                tx.insert_entity(
                    &id,
                    crate::model::Kind::Document,
                    &format!("Backup document {index:05}"),
                    &now,
                )?;
                tx.connection().execute(
                    "INSERT INTO document(id,blob,media_type) VALUES(?1,?2,'application/octet-stream')",
                    rusqlite::params![
                        crate::id::parse_id_bytes(&id)?,
                        crate::blob::require_hash("blob", &hash)?.as_slice(),
                    ],
                )?;
            }
            Ok(())
        })?;
    }
    Ok(())
}

pub fn backup_owned_blob_counts(vault: &crate::Vault) -> crate::Result<(u64, u64)> {
    vault.read(|connection| {
        let blobs: i64 = connection.query_row("SELECT COUNT(*) FROM blob", [], |row| row.get(0))?;
        let owners: i64 = connection.query_row(
            "SELECT COUNT(*) FROM document d JOIN entity e ON e.id=d.id JOIN blob b ON b.hash=d.blob WHERE e.title LIKE 'Backup document %'",
            [],
            |row| row.get(0),
        )?;
        let nonnegative = |count| {
            u64::try_from(count).map_err(|_| crate::error::VaultError::Invariant {
                context: "a backup fixture row count is negative".into(),
            })
        };
        Ok((nonnegative(blobs)?, nonnegative(owners)?))
    })
}

#[cfg(feature = "backup-test-support")]
pub fn backup_blob_read_probe(
    vault: &crate::Vault,
) -> crate::Result<std::sync::Arc<std::sync::atomic::AtomicUsize>> {
    let observed = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    {
        let mut probes = BACKUP_BLOB_PROBES.lock().expect("backup blob probe lock");
        probes.retain(|(_, counter)| counter.strong_count() > 0);
        probes.push((
            vault.path().to_owned(),
            std::sync::Arc::downgrade(&observed),
        ));
    }
    vault.with_exclusive_connection(|connection| {
        install_backup_blob_probe(connection, vault.path())
    })?;
    Ok(observed)
}

#[cfg(feature = "backup-test-support")]
pub(crate) fn install_backup_blob_probe(
    connection: &mut rusqlite::Connection,
    path: &std::path::Path,
) -> rusqlite::Result<()> {
    let counters = BACKUP_BLOB_PROBES
        .lock()
        .expect("backup blob probe lock")
        .iter()
        .filter(|(target, _)| target == path)
        .filter_map(|(_, counter)| counter.upgrade())
        .collect::<Vec<_>>();
    if counters.is_empty() {
        return Ok(());
    }
    connection.authorizer(Some(move |context: rusqlite::hooks::AuthContext<'_>| {
        if matches!(
            context.action,
            rusqlite::hooks::AuthAction::Read {
                table_name: "blob",
                ..
            }
        ) {
            for counter in &counters {
                counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
            rusqlite::hooks::Authorization::Deny
        } else {
            rusqlite::hooks::Authorization::Allow
        }
    }))
}

#[cfg(feature = "backup-test-support")]
pub fn clear_backup_blob_read_probe(vault: &crate::Vault) -> crate::Result<()> {
    BACKUP_BLOB_PROBES
        .lock()
        .expect("backup blob probe lock")
        .retain(|(path, _)| path != vault.path());
    vault.with_exclusive_connection(|connection| {
        connection.authorizer(
            None::<fn(rusqlite::hooks::AuthContext<'_>) -> rusqlite::hooks::Authorization>,
        )
    })
}

#[derive(Debug)]
pub struct BackupReadyWork {
    pub rows: usize,
    pub full_scan_steps: i32,
    pub sort_operations: i32,
    pub vm_steps: i32,
}

pub fn backup_ready_work(
    state: &crate::backup::state::DeviceState,
) -> crate::backup::Result<BackupReadyWork> {
    let mut statement = state
        .connection()
        .prepare(crate::backup::state::READY_SMALL_SQL)?;
    let rows = statement
        .query_map([1_i64, 32], |row| row.get::<_, Vec<u8>>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?
        .len();
    Ok(BackupReadyWork {
        rows,
        full_scan_steps: statement.get_status(rusqlite::StatementStatus::FullscanStep),
        sort_operations: statement.get_status(rusqlite::StatementStatus::Sort),
        vm_steps: statement.get_status(rusqlite::StatementStatus::VmStep),
    })
}

#[derive(Debug)]
pub struct BackupOwnerWork {
    pub rows: usize,
    pub full_scan_steps: i32,
    pub sort_operations: i32,
    pub vm_steps: i32,
    pub query_plan: Vec<String>,
}

pub fn backup_owner_work(
    vault: &crate::Vault,
    hash: &centraid_media::sealed::PlaintextHash,
) -> crate::Result<BackupOwnerWork> {
    let sql = crate::backup::files::owners_for_hash_query();
    vault.read(|connection| {
        let mut statement = connection.prepare(&sql)?;
        let rows = statement
            .query_map([hash.as_bytes().as_slice()], |row| row.get::<_, Vec<u8>>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?
            .len();
        let mut explain = connection.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?;
        let query_plan = explain
            .query_map([hash.as_bytes().as_slice()], |row| row.get(3))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(BackupOwnerWork {
            rows,
            full_scan_steps: statement.get_status(rusqlite::StatementStatus::FullscanStep),
            sort_operations: statement.get_status(rusqlite::StatementStatus::Sort),
            vm_steps: statement.get_status(rusqlite::StatementStatus::VmStep),
            query_plan,
        })
    })
}

pub fn backup_owner_query_probe(
    vault: &crate::Vault,
) -> crate::Result<std::sync::Arc<std::sync::atomic::AtomicUsize>> {
    let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let observed = std::sync::Arc::clone(&calls);
    let sql = crate::backup::files::owners_for_hash_query();
    vault.with_exclusive_connection(|connection| {
        connection.trace_v2(
            rusqlite::trace::TraceEventCodes::SQLITE_TRACE_STMT,
            Some(move |event: rusqlite::trace::TraceEvent<'_>| {
                if let rusqlite::trace::TraceEvent::Stmt(statement, _) = event
                    && statement.sql() == sql
                {
                    observed.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
            }),
        )
    })?;
    Ok(calls)
}

pub fn clear_backup_owner_query_probe(vault: &crate::Vault) -> crate::Result<()> {
    vault.with_exclusive_connection(|connection| {
        connection.trace_v2(
            rusqlite::trace::TraceEventCodes::empty(),
            None::<fn(rusqlite::trace::TraceEvent<'_>)>,
        )
    })
}

#[cfg(feature = "backup-test-support")]
type BackupOpenProbe = (
    std::path::PathBuf,
    std::sync::Weak<std::sync::atomic::AtomicUsize>,
);
#[cfg(feature = "backup-test-support")]
static BACKUP_OPEN_PROBES: std::sync::Mutex<Vec<BackupOpenProbe>> =
    std::sync::Mutex::new(Vec::new());

#[cfg(feature = "backup-test-support")]
pub fn backup_open_probe(path: &std::path::Path) -> std::sync::Arc<std::sync::atomic::AtomicUsize> {
    let observed = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mut probes = BACKUP_OPEN_PROBES.lock().expect("backup open probe lock");
    probes.retain(|(_, counter)| counter.strong_count() > 0);
    probes.push((path.to_owned(), std::sync::Arc::downgrade(&observed)));
    observed
}

#[cfg(feature = "backup-test-support")]
pub(crate) fn record_backup_open_quick_check(path: &std::path::Path) {
    let mut probes = BACKUP_OPEN_PROBES.lock().expect("backup open probe lock");
    probes.retain(|(_, counter)| counter.strong_count() > 0);
    for (target, counter) in probes.iter() {
        if target == path
            && let Some(counter) = counter.upgrade()
        {
            counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }
}

pub fn seed_shared_live_photo(
    vault: &crate::Vault,
    still: (centraid_media::sealed::PlaintextHash, u64),
    motion: (centraid_media::sealed::PlaintextHash, u64),
    taken_at_ms: i64,
) -> crate::Result<([u8; 16], [u8; 16])> {
    let mut ids = [vault.ids().next(), vault.ids().next()];
    ids.sort();
    let plain = crate::id::parse_id_bytes(&ids[0])?;
    let live = crate::id::parse_id_bytes(&ids[1])?;
    let at = crate::clock::format_iso_ms(taken_at_ms);
    vault.commit(|tx| {
        for (hash, size) in [still, motion] {
            crate::blob::stage(tx.connection(), &hash.to_hex(), size as i64)?;
        }
        for (id, title) in [(&ids[0], "Plain photo"), (&ids[1], "Live Photo")] {
            tx.insert_entity(id, crate::model::Kind::Photo, title, &at)?;
        }
        tx.connection().execute(
            "INSERT INTO photo(id,blob,media_type,form,taken_at,effective_at) VALUES(?1,?2,'image/jpeg','photo',?3,?3)",
            rusqlite::params![plain.as_slice(), still.0.as_bytes().as_slice(), taken_at_ms],
        )?;
        tx.connection().execute(
            "INSERT INTO photo(id,blob,motion_blob,media_type,form,taken_at,effective_at) VALUES(?1,?2,?3,'image/jpeg','photo',?4,?4)",
            rusqlite::params![live.as_slice(), still.0.as_bytes().as_slice(), motion.0.as_bytes().as_slice(), taken_at_ms],
        )?;
        Ok(())
    })?;
    Ok((plain, live))
}

#[cfg(feature = "backup-test-support")]
static BACKUP_BLOB_PROBES: std::sync::Mutex<Vec<BackupOpenProbe>> =
    std::sync::Mutex::new(Vec::new());

#[derive(Clone, Debug, PartialEq)]
pub struct CameraPhoto {
    pub id: String,
    pub blob: Vec<u8>,
    pub motion: Option<Vec<u8>>,
    pub edited_from: Option<String>,
    pub taken_at: Option<i64>,
    pub effective_at: i64,
    pub title: String,
    pub edit_version: i64,
    pub offset_min: Option<i64>,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
}

pub fn camera_photos(vault: &crate::Vault) -> crate::Result<Vec<CameraPhoto>> {
    vault.read(|connection| {
        Ok(connection.prepare("SELECT p.id,p.blob,p.motion_blob,p.edited_from,p.taken_at,p.effective_at,e.title,e.edit_version,p.offset_min,p.lat,p.lon FROM photo p JOIN entity e ON e.id=p.id ORDER BY e.n")?
            .query_map([], |row| Ok(CameraPhoto {
                id:crate::id::get_id(row,0)?,blob:row.get(1)?,motion:row.get(2)?,
                edited_from:crate::id::get_opt_id(row,3)?,taken_at:row.get(4)?,effective_at:row.get(5)?,
                title:row.get(6)?,edit_version:row.get(7)?,offset_min:row.get(8)?,lat:row.get(9)?,lon:row.get(10)?
            }))?.collect::<rusqlite::Result<_>>()?)
    })
}

pub fn camera_source_photo(
    vault: &crate::Vault,
    external_id: &str,
) -> crate::Result<Option<String>> {
    use rusqlite::OptionalExtension as _;
    vault.read(|connection| {
        Ok(connection
            .query_row(
                "SELECT entity_id FROM source WHERE external_id=?1 AND system='camera_roll'",
                [external_id],
                |row| crate::id::get_opt_id(row, 0),
            )
            .optional()?
            .flatten())
    })
}

pub fn seed_backup_files(vault: &crate::Vault, count: u32) -> crate::Result<()> {
    let store = vault
        .blobs()
        .ok_or_else(|| crate::error::VaultError::Invariant {
            context: "the backup fixture requires a ByteStore".to_owned(),
        })?;
    vault.commit(|tx| {
        for index in 0..count {
            let content = index.to_be_bytes();
            let hash =
                store
                    .put(&content)
                    .map_err(|error| crate::error::VaultError::Invariant {
                        context: format!("writing a backup fixture file: {error}"),
                    })?;
            crate::blob::stage(tx.connection(), &hash, content.len() as i64)?;
        }
        Ok(())
    })?;
    Ok(())
}

pub fn interrupt_backup_verdict(
    state: &crate::backup::state::DeviceState,
    interrupt: bool,
) -> crate::backup::Result<()> {
    state.connection().execute_batch(if interrupt {
        "CREATE TRIGGER interrupt_verdict BEFORE UPDATE OF checked_head ON gateway
         WHEN NEW.checked_head IS NOT NULL BEGIN SELECT RAISE(ABORT, 'interrupted'); END;"
    } else {
        "DROP TRIGGER interrupt_verdict"
    })?;
    Ok(())
}

pub fn interrupt_backup_edit_tracking(
    state: &crate::backup::state::DeviceState,
    interrupt: bool,
) -> crate::backup::Result<()> {
    if interrupt {
        state.connection().execute_batch("CREATE TRIGGER test_lost_backup_edit BEFORE INSERT ON entity_backup_edit BEGIN SELECT RAISE(ABORT,'lost ledger commit'); END;")?;
    } else {
        state
            .connection()
            .execute_batch("DROP TRIGGER test_lost_backup_edit")?;
    }
    Ok(())
}

pub fn lose_backup_reconciliation(
    state: &crate::backup::state::DeviceState,
) -> crate::backup::Result<()> {
    state
        .connection()
        .execute("UPDATE sync_meta SET reconciled_writes_floor = 1000000", [])?;
    Ok(())
}

pub fn remove_backup_blob_tracking(
    state: &crate::backup::state::DeviceState,
    hash: &crate::backup::naming::PlaintextHash,
) -> crate::backup::Result<()> {
    state.connection().execute(
        "DELETE FROM blob_state WHERE hash=?1",
        [hash.as_bytes().as_slice()],
    )?;
    Ok(())
}

pub struct WidgetTotals {
    pub water_entries: i64,
    pub open_reminders: i64,
    pub recorded_doses: i64,
}

pub fn widget_totals(vault: &crate::Vault) -> crate::Result<WidgetTotals> {
    vault.read(|db| {
        Ok(db.query_row(
            "SELECT (SELECT count(*) FROM reading WHERE metric='water_ml'),
                (SELECT count(*) FROM task WHERE status='open'),
                (SELECT count(*) FROM medicine_dose)",
            [],
            |r| {
                Ok(WidgetTotals {
                    water_entries: r.get(0)?,
                    open_reminders: r.get(1)?,
                    recorded_doses: r.get(2)?,
                })
            },
        )?)
    })
}

pub fn interrupt_water_log(vault: &crate::Vault, fail: bool) -> crate::Result<()> {
    vault.commit(|tx| {
        tx.connection().execute_batch(if fail {
            "CREATE TEMP TRIGGER refuse_drink BEFORE INSERT ON reading
             WHEN NEW.metric='water_ml' BEGIN SELECT RAISE(ABORT,'Full'); END;"
        } else {
            "DROP TRIGGER refuse_drink;"
        })?;
        Ok(())
    })?;
    Ok(())
}

/// How many items Locker holds, those in the trash with them.
#[must_use]
pub fn locker_items(connection: &Connection) -> i64 {
    rows_of(connection, "SELECT count(*) FROM locker_item")
}

/// How many of them were ever used.
#[must_use]
pub fn locker_items_used(connection: &Connection) -> i64 {
    rows_of(
        connection,
        "SELECT count(*) FROM locker_item WHERE last_used_at IS NOT NULL",
    )
}

#[must_use]
pub fn locker_passkeys(connection: &Connection) -> i64 {
    rows_of(connection, "SELECT count(*) FROM locker_item_passkey")
}

/// Every file kept in Locker, in order: its field's id and the hash its sealed bytes are stored under.
#[must_use]
pub fn locker_files(connection: &Connection) -> Vec<(String, String)> {
    pairs(
        connection,
        "SELECT id, hex(value_blob) FROM locker_item_field WHERE kind = 'file' ORDER BY position, id",
    )
    .into_iter()
    .map(|(id, blob)| (id, blob.to_lowercase()))
    .collect()
}

/// How many documents, photos and pictures made from either a vault holds.
#[must_use]
pub fn documents_photos_and_derivatives(connection: &Connection) -> i64 {
    rows_of(
        connection,
        "SELECT (SELECT count(*) FROM document) + (SELECT count(*) FROM photo)
              + (SELECT count(*) FROM derivative)",
    )
}

fn rows_of(connection: &Connection, sql: &str) -> i64 {
    connection
        .query_row(sql, [], |row| row.get(0))
        .expect("a count")
}

/// Give each of two logins the other's sealed password, and cut every passkey's key short.
///
/// # Errors
/// SQLite's refusal to open or write the file.
pub fn damage_locker(path: &std::path::Path) -> rusqlite::Result<()> {
    Connection::open(path)?.execute_batch(
        "CREATE TEMP TABLE cell AS SELECT item_id, value_sealed FROM locker_item_field
           WHERE field_key = 'password';
         UPDATE locker_item_field SET value_sealed = (
           SELECT cell.value_sealed FROM cell WHERE cell.item_id <> locker_item_field.item_id)
          WHERE field_key = 'password';
         UPDATE locker_item_passkey SET private_key = substr(private_key, 1, 40);",
    )
}
