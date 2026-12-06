//! A vault file names its format ([#1146](https://github.com/srikanth235/centraid/issues/1146), D3).
//!
//! Two facts say which model a file holds, and both are checked when the file is opened and when a
//! restored copy is laid down, before anything depends on it:
//!
//! - **`application_id`**, [`APPLICATION_ID`]: which model made the file. The model before
//!   [#1135](https://github.com/srikanth235/centraid/issues/1135) wrote [`EARLIER_APPLICATION_ID`];
//!   there is no compatibility with it (R-FP-10), so such a file is refused with a sentence, never
//!   migrated and never read by guesswork.
//! - **A schema digest**, [`SCHEMA_DIGEST`]: BLAKE3 over the file's `sqlite_schema`, so a file whose
//!   tables are not the ones this build was written against is refused, whoever changed them.
//!
//! **Any change to `contracts/migrations/001_baseline.sql` changes the digest**, and the test
//! `the_schema_digest_is_the_founded_files` fails with the new value until [`SCHEMA_DIGEST`] is
//! updated in the same change. That is the point: a schema change cannot land without the
//! constant that names it.

use rusqlite::Connection;

/// `CEN2` as a big-endian four-byte tag: the `application_id` a vault of the #1135 model carries,
/// so `file` and a human can tell one from any other SQLite database, and from `CEN1`, the model
/// before it.
pub const APPLICATION_ID: i64 = 0x4345_4e32;

/// `CEIX`: the `application_id` of the attached `<stem>.index.db` (#1214, A15): derived data (the
/// search indexes, the alerts, the spatial index) in a file of its own, founded from its own ladder
/// (`contracts/migrations/index/`), never in a snapshot, rebuilt on a restore.
pub const INDEX_APPLICATION_ID: i64 = 0x4345_4958;

/// `CEN1`: what the model before #1135 wrote. Refused, never opened (R-FP-10).
pub const EARLIER_APPLICATION_ID: i64 = 0x4345_4e31;

/// The digest of the schema this build founds: see [`schema_digest`]. Updated with every change
/// to the baseline, and held to the founded file by a test.
pub const SCHEMA_DIGEST: &str = "dabaf2b77bc3c4dbf7651977ccecb8042ab101e9e676d0fdca46cee18179a9a5";

/// BLAKE3, in hex, over the file's canonical structural metadata:
/// - each table's columns (`PRAGMA table_xinfo`), foreign keys (`PRAGMA foreign_key_list`),
///   table options (`STRICT`, `WITHOUT ROWID`), normalized `CHECK (...)` constraints, and
///   indexes (`PRAGMA index_list` + `PRAGMA index_xinfo` + partial `WHERE` predicates), in canonical
///   sorted order;
/// - each trigger and view's type, name, table name, and comment-free whitespace-collapsed SQL.
///
/// Hashing structural metadata rather than raw `CREATE TABLE` DDL ensures an `ALTER TABLE ADD
/// COLUMN` migration produces the exact same digest as a freshly founded table with that column.
///
/// # Errors
/// SQLite's refusal to read the schema.
pub fn schema_digest(connection: &Connection) -> rusqlite::Result<String> {
    let mut statement = connection.prepare(
        "SELECT type, name, tbl_name, coalesce(sql, '') FROM sqlite_schema ORDER BY type, name",
    )?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let index_sqls: std::collections::HashMap<&str, &str> = rows
        .iter()
        .filter(|(kind, _, _, _)| kind == "index")
        .map(|(_, name, _, sql)| (name.as_str(), sql.as_str()))
        .collect();

    let mut hasher = blake3::Hasher::new();
    for (kind, name, table, sql) in &rows {
        if name.starts_with("sqlite_") || crate::log::guard::is_fts_shadow(name) {
            continue;
        }
        match kind.as_str() {
            "table" => {
                hash_parts(&mut hasher, &["table", name]);
                hash_table_structure(connection, name, sql, &index_sqls, &mut hasher)?;
            }
            "trigger" | "view" => {
                hash_parts(
                    &mut hasher,
                    &[kind.as_str(), name, table, &normalised(sql)],
                );
            }
            // Indexes are hashed structurally under their owning table via PRAGMA index_list.
            "index" => {}
            other => {
                hash_parts(&mut hasher, &[other, name, table, &normalised(sql)]);
            }
        }
    }
    Ok(hasher.finalize().to_hex().to_string())
}

fn hash_parts(hasher: &mut blake3::Hasher, parts: &[&str]) {
    for part in parts {
        hasher.update(part.as_bytes());
        hasher.update(&[0]);
    }
    hasher.update(b"\n");
}

fn hash_table_structure(
    connection: &Connection,
    table: &str,
    table_sql: &str,
    index_sqls: &std::collections::HashMap<&str, &str>,
    hasher: &mut blake3::Hasher,
) -> rusqlite::Result<()> {
    let quoted = crate::log::quoted(table);

    // 1. Columns (sorted by name so ALTER TABLE ADD COLUMN matches fresh CREATE TABLE).
    let mut col_stmt = connection.prepare(&format!("PRAGMA table_xinfo({quoted})"))?;
    let mut cols: Vec<(String, String, i64, String, i64, i64)> = col_stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)?,
                row.get::<_, Option<String>>(4)?.unwrap_or_default(),
                row.get::<_, i64>(5)?,
                row.get::<_, i64>(6)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    cols.sort();
    for (name, ty, notnull, dflt, pk, hidden) in cols {
        hash_parts(
            hasher,
            &[
                "col",
                &name,
                &ty,
                &notnull.to_string(),
                &dflt,
                &pk.to_string(),
                &hidden.to_string(),
            ],
        );
    }

    // 2. Foreign keys (grouped by FK id, sorted canonically).
    struct FkGroup {
        ref_table: String,
        cols: Vec<(i64, String, String)>,
        on_update: String,
        on_delete: String,
    }
    #[derive(PartialEq, Eq, PartialOrd, Ord)]
    struct CanonicalFk {
        ref_table: String,
        pairs: Vec<(String, String)>,
        on_update: String,
        on_delete: String,
    }
    let mut fk_stmt = connection.prepare(&format!("PRAGMA foreign_key_list({quoted})"))?;
    let mut fk_groups: std::collections::BTreeMap<i64, FkGroup> = std::collections::BTreeMap::new();
    let fk_rows = fk_stmt.query_map([], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, i64>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, Option<String>>(4)?.unwrap_or_default(),
            row.get::<_, String>(5)?,
            row.get::<_, String>(6)?,
        ))
    })?;
    for row in fk_rows {
        let (id, seq, ref_table, from, to, on_update, on_delete) = row?;
        let entry = fk_groups.entry(id).or_insert_with(|| FkGroup {
            ref_table,
            cols: Vec::new(),
            on_update,
            on_delete,
        });
        entry.cols.push((seq, from, to));
    }
    let mut canonical_fks: Vec<CanonicalFk> = fk_groups
        .into_values()
        .map(|mut group| {
            group.cols.sort_by_key(|(seq, _, _)| *seq);
            let pairs = group.cols.into_iter().map(|(_, f, t)| (f, t)).collect();
            CanonicalFk {
                ref_table: group.ref_table,
                pairs,
                on_update: group.on_update,
                on_delete: group.on_delete,
            }
        })
        .collect();
    canonical_fks.sort();
    for fk in canonical_fks {
        let cols_str = fk
            .pairs
            .into_iter()
            .map(|(f, t)| format!("{f}->{t}"))
            .collect::<Vec<_>>()
            .join(",");
        hash_parts(
            hasher,
            &["fk", &fk.ref_table, &cols_str, &fk.on_update, &fk.on_delete],
        );
    }

    // 3. Indexes (named + autoindexes, with index_xinfo columns, sorted canonically).
    let mut idx_stmt = connection.prepare(&format!("PRAGMA index_list({quoted})"))?;
    let idx_list: Vec<(String, i64, String, i64)> = idx_stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, i64>(4)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut canonical_idxs: Vec<(String, i64, String, i64, String, String)> = Vec::new();
    for (idx_name, unique, origin, partial) in idx_list {
        let idx_quoted = crate::log::quoted(&idx_name);
        let mut xinfo_stmt = connection.prepare(&format!("PRAGMA index_xinfo({idx_quoted})"))?;
        let mut xcols: Vec<(i64, String, i64, String, i64)> = xinfo_stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, Option<String>>(2)?.unwrap_or_default(),
                    row.get::<_, i64>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, i64>(5)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        xcols.sort_by_key(|(seq, _, _, _, _)| *seq);
        let xcols_str = xcols
            .into_iter()
            .map(|(_, col, desc, coll, key)| format!("{col}:{desc}:{coll}:{key}"))
            .collect::<Vec<_>>()
            .join(",");
        let where_clause = if partial != 0 {
            index_sqls
                .get(idx_name.as_str())
                .map(|sql| partial_index_where(sql))
                .unwrap_or_default()
        } else {
            String::new()
        };
        let key_name = if idx_name.starts_with("sqlite_autoindex_") {
            "_auto".to_owned()
        } else {
            idx_name
        };
        canonical_idxs.push((key_name, unique, origin, partial, xcols_str, where_clause));
    }
    canonical_idxs.sort();
    for (idx_name, unique, origin, partial, xcols_str, where_clause) in canonical_idxs {
        hash_parts(
            hasher,
            &[
                "idx",
                &idx_name,
                &unique.to_string(),
                &origin,
                &partial.to_string(),
                &xcols_str,
                &where_clause,
            ],
        );
    }

    // 4. Table options (STRICT, WITHOUT ROWID) and normalized CHECK constraints.
    let norm_sql = normalised(table_sql);
    let (is_strict, is_without_rowid) = table_options(&norm_sql);
    if is_strict {
        hash_parts(hasher, &["opt", "strict"]);
    }
    if is_without_rowid {
        hash_parts(hasher, &["opt", "without_rowid"]);
    }
    for clause in check_constraints(&norm_sql) {
        hash_parts(hasher, &["check", &clause]);
    }

    Ok(())
}

fn skip_quoted(bytes: &[u8], i: usize) -> Option<usize> {
    let delim = bytes[i];
    let close = match delim {
        b'\'' | b'"' | b'`' => delim,
        b'[' => b']',
        _ => return None,
    };
    let mut j = i + 1;
    while j < bytes.len() {
        if bytes[j] == close {
            if delim != b'[' && j + 1 < bytes.len() && bytes[j + 1] == close {
                j += 2;
                continue;
            }
            return Some(j + 1);
        }
        j += 1;
    }
    Some(bytes.len())
}

fn is_ident_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn table_options(norm_sql: &str) -> (bool, bool) {
    let bytes = norm_sql.as_bytes();
    let mut i = 0;
    let mut last_close = None;
    while i < bytes.len() {
        if let Some(next) = skip_quoted(bytes, i) {
            i = next;
            continue;
        }
        if bytes[i] == b')' {
            last_close = Some(i);
        }
        i += 1;
    }
    let Some(end) = last_close else {
        return (false, false);
    };
    let tail = norm_sql[end + 1..].to_ascii_uppercase();
    let words: Vec<&str> = tail
        .split(|c: char| !c.is_ascii_alphabetic())
        .filter(|w| !w.is_empty())
        .collect();
    let strict = words.contains(&"STRICT");
    let without_rowid = words.windows(2).any(|w| w == ["WITHOUT", "ROWID"]);
    (strict, without_rowid)
}

fn check_constraints(norm_sql: &str) -> Vec<String> {
    let bytes = norm_sql.as_bytes();
    let mut checks = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if let Some(next) = skip_quoted(bytes, i) {
            i = next;
            continue;
        }
        if i + 5 <= bytes.len()
            && norm_sql[i..i + 5].eq_ignore_ascii_case("CHECK")
            && (i == 0 || !is_ident_byte(bytes[i - 1]))
            && (i + 5 == bytes.len() || !is_ident_byte(bytes[i + 5]))
        {
            let mut j = i + 5;
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b'(' {
                let start = j + 1;
                j += 1;
                let mut depth = 1usize;
                while j < bytes.len() && depth > 0 {
                    if let Some(next) = skip_quoted(bytes, j) {
                        j = next;
                        continue;
                    }
                    match bytes[j] {
                        b'(' => depth += 1,
                        b')' => depth -= 1,
                        _ => {}
                    }
                    j += 1;
                }
                if depth == 0 {
                    checks.push(norm_sql[start..j - 1].trim().to_owned());
                    i = j;
                    continue;
                }
            }
        }
        i += 1;
    }
    checks.sort();
    checks
}

fn partial_index_where(idx_sql: &str) -> String {
    let norm = normalised(idx_sql);
    let bytes = norm.as_bytes();
    let mut depth = 0usize;
    let mut i = 0;
    while i < bytes.len() {
        if let Some(next) = skip_quoted(bytes, i) {
            i = next;
            continue;
        }
        match bytes[i] {
            b'(' => {
                depth += 1;
                i += 1;
            }
            b')' => {
                depth = depth.saturating_sub(1);
                i += 1;
            }
            _ if depth == 0
                && i + 5 <= bytes.len()
                && norm[i..i + 5].eq_ignore_ascii_case("WHERE")
                && (i == 0 || !is_ident_byte(bytes[i - 1]))
                && (i + 5 == bytes.len() || !is_ident_byte(bytes[i + 5])) =>
            {
                return norm[i + 5..].trim().to_owned();
            }
            _ => i += 1,
        }
    }
    String::new()
}

/// The statement without its comments, whitespace collapsed to single spaces. A quoted string is
/// copied as it stands.
fn normalised(sql: &str) -> String {
    let mut out = String::with_capacity(sql.len());
    let mut chars = sql.chars().peekable();
    let mut quote: Option<char> = None;
    let mut space = false;
    while let Some(c) = chars.next() {
        if let Some(open) = quote {
            out.push(c);
            if c == open {
                quote = None;
            }
            continue;
        }
        match c {
            '\'' | '"' | '`' => {
                if space && !out.is_empty() {
                    out.push(' ');
                }
                space = false;
                quote = Some(c);
                out.push(c);
            }
            '-' if chars.peek() == Some(&'-') => {
                for skipped in chars.by_ref() {
                    if skipped == '\n' {
                        break;
                    }
                }
                space = true;
            }
            c if c.is_whitespace() => space = true,
            c => {
                if space && !out.is_empty() {
                    out.push(' ');
                }
                space = false;
                out.push(c);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_statement_is_read_without_comments_and_with_one_space_between_words() {
        assert_eq!(
            normalised("CREATE TABLE t (\n  a  TEXT, -- a comment 'with a quote\n  b TEXT\n)"),
            "CREATE TABLE t ( a TEXT, b TEXT )"
        );
        // A quoted string keeps its spaces and its dashes.
        assert_eq!(
            normalised("CHECK (x <> 'a  --  b')"),
            "CHECK (x <> 'a  --  b')"
        );
    }

    #[test]
    fn alter_table_add_column_matches_freshly_founded_schema_digest() {
        let fresh = Connection::open_in_memory().expect("in-memory db");
        fresh
            .execute_batch(
                "CREATE TABLE t (a TEXT PRIMARY KEY, b INTEGER NOT NULL DEFAULT 0 CHECK (b >= 0)) STRICT;
                 CREATE INDEX t_b ON t(b) WHERE b > 0;",
            )
            .expect("fresh");

        let altered = Connection::open_in_memory().expect("in-memory db");
        altered
            .execute_batch(
                "CREATE TABLE t (a TEXT PRIMARY KEY) STRICT;
                 ALTER TABLE t ADD COLUMN b INTEGER NOT NULL DEFAULT 0 CHECK (b >= 0);
                 CREATE INDEX t_b ON t(b) WHERE b > 0;",
            )
            .expect("altered");

        assert_eq!(
            schema_digest(&fresh).expect("fresh digest"),
            schema_digest(&altered).expect("altered digest")
        );
    }

    #[test]
    fn schema_digest_captures_check_constraints_table_options_and_partial_where() {
        let base = Connection::open_in_memory().expect("in-memory db");
        base.execute_batch(
            "CREATE TABLE t (id TEXT PRIMARY KEY, n INTEGER NOT NULL CHECK (n >= 0)) STRICT;
             CREATE INDEX t_n ON t(n) WHERE n > 0;",
        )
        .expect("base");
        let d_base = schema_digest(&base).expect("base digest");

        let diff_check = Connection::open_in_memory().expect("in-memory db");
        diff_check
            .execute_batch(
                "CREATE TABLE t (id TEXT PRIMARY KEY, n INTEGER NOT NULL CHECK (n >= 1)) STRICT;
                 CREATE INDEX t_n ON t(n) WHERE n > 0;",
            )
            .expect("diff_check");
        assert_ne!(d_base, schema_digest(&diff_check).expect("diff check"));

        let no_strict = Connection::open_in_memory().expect("in-memory db");
        no_strict
            .execute_batch(
                "CREATE TABLE t (id TEXT PRIMARY KEY, n INTEGER NOT NULL CHECK (n >= 0));
                 CREATE INDEX t_n ON t(n) WHERE n > 0;",
            )
            .expect("no_strict");
        assert_ne!(d_base, schema_digest(&no_strict).expect("no strict"));

        let diff_where = Connection::open_in_memory().expect("in-memory db");
        diff_where
            .execute_batch(
                "CREATE TABLE t (id TEXT PRIMARY KEY, n INTEGER NOT NULL CHECK (n >= 0)) STRICT;
                 CREATE INDEX t_n ON t(n) WHERE n > 10;",
            )
            .expect("diff_where");
        assert_ne!(d_base, schema_digest(&diff_where).expect("diff where"));
    }

    #[test]
    fn the_two_application_ids_are_distinct_tags() {
        assert_eq!(APPLICATION_ID.to_be_bytes()[4..], *b"CEN2");
        assert_eq!(EARLIER_APPLICATION_ID.to_be_bytes()[4..], *b"CEN1");
        assert_ne!(APPLICATION_ID, crate::backup::state::STATE_APPLICATION_ID);
        assert_eq!(INDEX_APPLICATION_ID.to_be_bytes()[4..], *b"CEIX");
        assert_ne!(INDEX_APPLICATION_ID, APPLICATION_ID);
    }

    /// THE CONSTANT IS THE FOUNDED FILE'S DIGEST. A change to the baseline moves it; when this
    /// fails, the value to put in [`SCHEMA_DIGEST`] is the `found` line.
    #[test]
    fn the_schema_digest_is_the_founded_files() {
        let dir = tempfile::tempdir().expect("a directory");
        let vault = crate::file::Vault::create(dir.path().join("vault.db")).expect("founds");
        let found = vault
            .read(|connection| Ok(schema_digest(connection)?))
            .expect("reads the schema");
        assert_eq!(
            found, SCHEMA_DIGEST,
            "the schema changed: put this in SCHEMA_DIGEST\nfound: {found}"
        );
    }
}
