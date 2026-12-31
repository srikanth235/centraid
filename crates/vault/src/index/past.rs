use std::collections::HashSet;

use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value as Json;

use crate::error::{Result, VaultError};
use crate::model::Kind;

pub const EARLIER_COLUMNS: &[(&str, &[&str])] = &[
    (
        "person",
        &[
            "given",
            "family",
            "phonetic",
            "nickname",
            "role",
            "org",
            "met",
            "prefix",
            "middle",
            "suffix",
            "department",
            "notes",
        ],
    ),
    ("person_org", &["org", "role", "department"]),
    ("person_date", &["label"]),
    ("contact_point", &["value", "label"]),
    ("place", &["address", "locality"]),
    ("note", &["mood"]),
    ("activity", &["notes"]),
    ("txn", &["memo", "check_number"]),
    ("txn_split", &["memo"]),
    (
        "event",
        &["description", "url", "conference_url", "location"],
    ),
    ("event_attachment", &["url", "title"]),
    // Guest names and addresses belong to their event. They are ordinary text, but still pass the
    // common ciphertext-prefix gate in `plain` before tokenisation.
    ("event_guest", &["name", "address"]),
    ("task", &["description", "url", "location_name"]),
    // A Locker item's PLAIN fields and a passkey's site (K3): never `value_sealed`, `private_key`
    // or any `lk1:` value ([`plain`]).
    ("locker_item_field", &["value_text"]),
    ("locker_item_passkey", &["rp_id"]),
];

pub const EARLIER_KINDS: [Kind; 10] = [
    Kind::Note,
    Kind::Event,
    Kind::Task,
    Kind::Person,
    Kind::Document,
    Kind::Photo,
    Kind::Transaction,
    Kind::Workout,
    Kind::Touch,
    Kind::LockerItem,
];

fn has_past(kind: Kind) -> bool {
    EARLIER_KINDS.contains(&kind)
}

#[must_use]
fn short_fields(state: &Json) -> (String, String) {
    let title_of = |state: &Json| {
        state
            .pointer("/entity/title")
            .and_then(Json::as_str)
            .map(str::to_owned)
    };
    let title = title_of(state).unwrap_or_default();
    let mut lines: Vec<&str> = Vec::new();
    for (table, columns) in EARLIER_COLUMNS {
        let Some(part) = state.get(table) else {
            continue;
        };
        let rows: Vec<&Json> = match part {
            Json::Array(rows) => rows.iter().collect(),
            row => vec![row],
        };
        for row in rows {
            for column in *columns {
                if BODY_COLUMNS.contains(&(*table, *column)) {
                    continue;
                }
                if let Some(text) = row.get(column).and_then(Json::as_str)
                    && !text.trim().is_empty()
                    && plain(text)
                {
                    lines.push(text);
                }
            }
        }
    }
    (title, lines.join("\n"))
}

pub(super) fn plain(value: &str) -> bool {
    !value.starts_with(crate::custody::locker_key::LOCKER_CIPHERTEXT_PREFIX)
}

fn parse(text: &str) -> Result<Json> {
    serde_json::from_str(text).map_err(|source| VaultError::Json {
        context: "a revision's state as the index reads it".to_owned(),
        source,
    })
}

const BODY_COLUMNS: &[(&str, &str)] = &[
    ("person", "met"),
    ("person", "notes"),
    ("event", "description"),
    ("event", "conference_url"),
    ("task", "description"),
    ("activity", "notes"),
    ("txn", "memo"),
    ("txn_split", "memo"),
];

fn prose(state: &Json, body: Option<&str>) -> String {
    let mut values = Vec::new();
    if let Some(body) = body.filter(|s| plain(s)) {
        values.push(body);
    }
    for (table, column) in BODY_COLUMNS {
        if let Some(value) = state.get(table) {
            let rows = match value {
                Json::Array(rows) => rows.iter().collect::<Vec<_>>(),
                row => vec![row],
            };
            for row in rows {
                if let Some(text) = row.get(column).and_then(Json::as_str).filter(|s| plain(s)) {
                    values.push(text);
                }
            }
        }
    }
    values.join("\n")
}

#[derive(Default)]
struct BodyWords {
    id: Option<i64>,
    text: String,
}

fn body_words(connection: &Connection, n: i64, body: &str) -> Result<BodyWords> {
    if body.is_empty() || !plain(body) {
        return Ok(BodyWords::default());
    }
    let words = centraid_ontology::text::search_index_words(body);
    let mut seen = HashSet::new();
    let unique: Vec<&str> = words
        .iter()
        .map(String::as_str)
        .filter(|word| seen.insert(*word))
        .collect();
    if unique.is_empty() {
        return Ok(BodyWords::default());
    }
    let json = serde_json::to_string(&unique).map_err(|source| VaultError::Json {
        context: "a revision's search words".to_owned(),
        source,
    })?;
    connection
        .prepare_cached(
            "INSERT INTO search_history_word(entity_n, term)
         SELECT ?1, value FROM json_each(?2) WHERE true
         ON CONFLICT(entity_n, term) DO NOTHING",
        )?
        .execute(params![n, json])?;
    let ids: Vec<u8> = connection
        .prepare_cached(
            "SELECT jsonb_group_array(w.rowid ORDER BY member.key)
           FROM json_each(?2) member
           JOIN search_history_word w ON w.entity_n = ?1 AND w.term = member.value",
        )?
        .query_row(params![n, json], |row| row.get(0))?;
    let existing = connection
        .prepare_cached("SELECT rowid FROM search_history_body WHERE entity_n = ?1 AND terms = ?2")?
        .query_row(params![n, ids], |row| row.get(0))
        .optional()?;
    let id = match existing {
        Some(id) => id,
        None => connection
            .prepare_cached(
                "INSERT INTO search_history_body(entity_n, terms) VALUES (?1, ?2) RETURNING rowid",
            )?
            .query_row(params![n, ids], |row| row.get(0))?,
    };
    Ok(BodyWords {
        id: Some(id),
        text: unique.join(" "),
    })
}

fn note_words_of(connection: &Connection, n: i64, body: &str) -> Result<BodyWords> {
    let (words, named) = crate::rich_text::search_words(body);
    body_words(connection, n, &[words, named].join("\n"))
}

fn write(
    connection: &Connection,
    n: i64,
    seq: i64,
    title: &str,
    facets: &str,
    body: &BodyWords,
) -> Result<()> {
    connection.prepare_cached("INSERT INTO search_history_state(entity_n,revision_seq) VALUES(?1,?2) ON CONFLICT(entity_n) DO UPDATE SET revision_seq=max(revision_seq,excluded.revision_seq)")?.execute(rusqlite::params![n,seq])?;
    if title.trim().is_empty() && facets.trim().is_empty() && body.id.is_none() {
        return Ok(());
    }
    let scope: String =
        connection.query_row("SELECT scope FROM search_entry WHERE rowid=?1", [n], |r| {
            r.get(0)
        })?;
    let rowid: i64 = connection
        .prepare_cached(
            "INSERT INTO search_past_doc (entity_n, revision_seq, scope, title, facets, body_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             RETURNING rowid",
        )?
        .query_row(params![n, seq, scope, title, facets, body.id], |row| {
            row.get(0)
        })?;
    super::batch::put(
        connection,
        super::batch::Table::Past,
        rowid,
        [
            &scope,
            &centraid_ontology::text::search_text(title),
            &centraid_ontology::text::search_text(facets),
            &body.text,
            "",
        ],
    )?;
    Ok(())
}

pub(crate) fn version_kept(
    connection: &Connection,
    id: &str,
    _seq: i64,
    _state: &Json,
    _body: Option<&str>,
) -> Result<()> {
    super::queue_id(connection, id)
}

fn newest_present(connection: &Connection, n: i64) -> Result<Option<i64>> {
    Ok(connection
        .prepare_cached("SELECT revision_seq FROM search_history_state WHERE entity_n=?1")?
        .query_row([n], |row| row.get(0))
        .optional()?)
}

pub(super) fn sync(connection: &Connection, n: i64, id: &str, kind: Kind) -> Result<()> {
    if !has_past(kind) {
        return Ok(());
    }
    let id_bytes = crate::id::parse_id_bytes(id)?;
    let mut last = newest_present(connection, n)?;
    if let Some(seq) = last
        && !connection
            .prepare_cached(
                "SELECT EXISTS(SELECT 1 FROM revision WHERE entity_id = ?1 AND seq = ?2)",
            )?
            .query_row(params![id_bytes, seq], |row| row.get::<_, bool>(0))?
    {
        forget_entity(connection, n)?;
        last = None;
    }
    refresh_scope(connection, n)?;
    let mut statement = connection.prepare_cached(
        "SELECT seq, state, body FROM revision WHERE entity_id = ?1 AND seq > ?2 ORDER BY seq",
    )?;
    let rows = statement
        .query_map(rusqlite::params![id_bytes, last.unwrap_or(0)], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    // An elided note body inherits the next newer saved body, or the live one (history::fill_body).
    for group in rows.split_inclusive(|(_, _, body)| kind != Kind::Note || body.is_some()) {
        let note_words = if kind != Kind::Note {
            None
        } else if let Some(body) = group.last().and_then(|(_, _, body)| body.as_deref()) {
            Some(note_words_of(connection, n, body)?)
        } else {
            let current = connection
                .prepare_cached("SELECT body FROM note WHERE id = ?1")?
                .query_row([id_bytes], |row| row.get::<_, String>(0))
                .optional()?
                .unwrap_or_default();
            Some(note_words_of(connection, n, &current)?)
        };
        for (seq, state, body) in group {
            let state = parse(state)?;
            let own;
            let words = match &note_words {
                Some(shared) => shared,
                None => {
                    own = body_words(connection, n, &prose(&state, body.as_deref()))?;
                    &own
                }
            };
            let (title, mut facets) = short_fields(&state);
            facets.push_str(&snapshot_facets(connection, &state)?);
            write(connection, n, *seq, &title, &facets, words)?;
        }
    }
    Ok(())
}

pub(crate) fn forget_entity(connection: &Connection, n: i64) -> Result<()> {
    let rowids: Vec<i64> = connection
        .prepare_cached("SELECT rowid FROM search_past_doc WHERE entity_n = ?1")?
        .query_map([n], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for rowid in rowids {
        super::erase::past(connection, rowid)?;
    }
    connection
        .prepare_cached("DELETE FROM search_past_doc WHERE entity_n = ?1")?
        .execute([n])?;
    connection
        .prepare_cached("DELETE FROM search_history_state WHERE entity_n=?1")?
        .execute([n])?;
    connection
        .prepare_cached("DELETE FROM search_history_body WHERE entity_n=?1")?
        .execute([n])?;
    connection
        .prepare_cached("DELETE FROM search_history_word WHERE entity_n=?1")?
        .execute([n])?;
    Ok(())
}

pub fn earlier_texts(connection: &Connection, id: &str) -> Result<Vec<String>> {
    let id_bytes = crate::id::parse_id_bytes(id)?;
    let mut statement = connection.prepare_cached(
        "SELECT d.title, d.facets, d.body
           FROM ix.search_past_text d
           JOIN entity e ON e.n = d.entity_n
          WHERE e.id = ?1
          ORDER BY d.revision_seq DESC",
    )?;
    let rows = statement
        .query_map([id_bytes], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows
        .into_iter()
        .map(|(title, facets, body)| {
            format!(
                "{title}\n{}",
                [facets, body]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n")
            )
        })
        .collect())
}

fn refresh_scope(connection: &Connection, n: i64) -> Result<()> {
    let scope =
        connection.query_row("SELECT scope FROM search_entry WHERE rowid=?1", [n], |r| {
            r.get::<_, String>(0)
        })?;
    let rows = connection
        .prepare_cached(
            "SELECT rowid,title,facets,body FROM search_past_text WHERE entity_n=?1 AND scope<>?2",
        )?
        .query_map(rusqlite::params![n, scope], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (rowid, title, facets, body) in rows {
        super::erase::past(connection, rowid)?;
        connection
            .prepare_cached("UPDATE search_past_doc SET scope=?2 WHERE rowid=?1")?
            .execute(rusqlite::params![rowid, scope])?;
        let indexed = centraid_ontology::text::search_text;
        super::batch::put(
            connection,
            super::batch::Table::Past,
            rowid,
            [&scope, &indexed(&title), &indexed(&facets), &body, ""],
        )?;
    }
    Ok(())
}
fn snapshot_facets(connection: &Connection, state: &Json) -> Result<String> {
    let mut facets = String::new();
    for pointer in [
        "/note/journal_on",
        "/event/starts",
        "/task/due",
        "/task/scheduled_on",
        "/txn/posted_on",
    ] {
        if let Some(date) = state.pointer(pointer).and_then(Json::as_str) {
            facets.push_str(&super::text::date_words(date));
        }
    }
    for pointer in ["/photo/taken_at", "/workout/starts", "/touch/starts"] {
        if let Some(ms) = state.pointer(pointer).and_then(Json::as_i64) {
            let offset = if pointer.starts_with("/photo/") {
                state
                    .pointer("/photo/offset_min")
                    .and_then(Json::as_i64)
                    .unwrap_or(0)
                    * 60_000
            } else {
                0
            };
            facets.push_str(&super::text::date_words(&crate::clock::format_iso_ms(
                ms.saturating_add(offset),
            )));
        }
    }
    if let (Some(minor), Some(account)) = (
        state.pointer("/txn/amount_minor").and_then(Json::as_i64),
        state.pointer("/txn/account_id").and_then(Json::as_str),
    ) {
        let bytes = crate::id::parse_id_bytes(account)?;
        let currency = connection
            .prepare_cached("SELECT currency FROM account WHERE id=?1")?
            .query_row([bytes], |r| r.get::<_, String>(0))
            .optional()?
            .unwrap_or_default();
        facets.push_str(&centraid_ontology::money::search_forms(minor, &currency));
    }
    Ok(facets)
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
                let words = body_words(tx.connection(), n, "quokka past")?;
                write(tx.connection(), n, large_seq, "OldTitle", "", &words)?;
                assert_eq!(newest_present(tx.connection(), n)?, Some(large_seq));
                let found: i64 = tx.connection().query_row(
                    "SELECT count(*) FROM search_past t
                       JOIN search_past_doc d ON d.rowid = t.rowid
                      WHERE search_past MATCH '\"quokka past\"'
                        AND d.entity_n = ?1 AND d.revision_seq = ?2",
                    rusqlite::params![n, large_seq],
                    |row| row.get(0),
                )?;
                assert_eq!(found, 1);
                let texts = earlier_texts(tx.connection(), &id)?;
                assert_eq!(texts, vec!["OldTitle\nquokka past".to_owned()]);
                forget_entity(tx.connection(), n)?;
                assert_eq!(newest_present(tx.connection(), n)?, None);
                Ok(())
            })
            .expect("writes and cleans up");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
