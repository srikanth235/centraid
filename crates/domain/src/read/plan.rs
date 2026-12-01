//! THE PLAN GATE (app-plane §2): each read passes `EXPLAIN QUERY PLAN` at test time, and a plan
//! outside its shape fails. The only exceptions are rows of the query-plan allowlist
//! (`contracts/ledgers/query-plans.json`), a count that only shrinks.

use rusqlite::Connection;

use super::{MAX_PAGE, ReadDecl, Shape};

/// One line of `EXPLAIN QUERY PLAN`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub id: i64,
    pub parent: i64,
    pub detail: String,
}

/// What a plan did that its shape forbids.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Finding {
    /// A full scan of a table or an index. Allowlistable.
    Scan(String),
    /// A temp B-tree for an `ORDER BY`, a `GROUP BY`, a `DISTINCT` or a compound. Allowlistable.
    TempBTree(String),
    /// A rule of the shape. Never allowlisted.
    Shape(String),
}

impl Finding {
    /// Whether an allowlist row can excuse it.
    #[must_use]
    pub const fn allowlistable(&self) -> bool {
        matches!(self, Self::Scan(_) | Self::TempBTree(_))
    }
}

impl std::fmt::Display for Finding {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Scan(text) => write!(out, "full scan: {text}"),
            Self::TempBTree(text) => write!(out, "temp B-tree: {text}"),
            Self::Shape(text) => write!(out, "{text}"),
        }
    }
}

/// The plan of `sql`, bound by `bind`.
///
/// # Errors
/// What SQLite refuses.
pub fn explain(
    connection: &Connection,
    sql: &str,
    bind: impl FnOnce(&mut rusqlite::Statement<'_>) -> rusqlite::Result<()>,
) -> rusqlite::Result<Vec<Line>> {
    let mut statement = connection.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?;
    bind(&mut statement)?;
    let mut rows = statement.raw_query();
    let mut lines = Vec::new();
    while let Some(row) = rows.next()? {
        lines.push(Line {
            id: row.get(0)?,
            parent: row.get(1)?,
            detail: row.get(3)?,
        });
    }
    Ok(lines)
}

/// The first word of a plan line's target: `entity` in `SEARCH entity AS e USING INDEX …`.
fn target(detail: &str) -> &str {
    detail.split_whitespace().nth(1).unwrap_or_default()
}

fn is_search(detail: &str) -> bool {
    detail.starts_with("SEARCH ")
}

const BOUNDED_YEAR_DAYS_CTE: &str = "centraid_year_days";

fn is_scan(detail: &str) -> bool {
    detail.starts_with("SCAN ")
        && !matches!(target(detail), "CONSTANT" | "")
        && !target(detail).starts_with('(')
}

fn sql_tokens(sql: &str) -> Vec<String> {
    let bytes = sql.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b == b'-' && bytes.get(i + 1) == Some(&b'-') {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            continue;
        }
        if b == b'\'' {
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\'' {
                    if bytes.get(i + 1) == Some(&b'\'') {
                        i += 2;
                        continue;
                    }
                    i += 1;
                    break;
                }
                i += 1;
            }
            tokens.push(String::from("'"));
            continue;
        }
        if matches!(b, b'"' | b'`' | b'[') {
            let close = if b == b'[' { b']' } else { b };
            i += 1;
            let mut ident = String::new();
            let mut seg_start = i;
            while i < bytes.len() {
                if bytes[i] == close {
                    ident.push_str(&sql[seg_start..i]);
                    if close != b']' && bytes.get(i + 1) == Some(&close) {
                        ident.push(close as char);
                        i += 2;
                        seg_start = i;
                        continue;
                    }
                    i += 1;
                    break;
                }
                i += 1;
            }
            tokens.push(ident.to_ascii_lowercase());
            continue;
        }
        if b.is_ascii_alphanumeric() || b == b'_' {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            tokens.push(sql[start..i].to_ascii_lowercase());
            continue;
        }
        tokens.push((b as char).to_string());
        i += 1;
    }
    tokens
}

/// Exempts `SCAN centraid_year_days` only when the query defines `centraid_year_days` as a
/// recursive CTE and never aliases a real table to that name (SQLite prints `SCAN <alias>` for
/// aliased table scans).
fn allows_year_days_cte_scan(read: &ReadDecl) -> bool {
    if read
        .tables()
        .any(|table| table.eq_ignore_ascii_case(BOUNDED_YEAR_DAYS_CTE))
    {
        return false;
    }
    let tokens = sql_tokens(read.sql);
    let mut defined_as_recursive_cte = false;
    for (idx, token) in tokens.iter().enumerate() {
        if token != BOUNDED_YEAR_DAYS_CTE {
            continue;
        }
        if tokens.get(idx + 1).map(String::as_str) == Some(".") {
            continue;
        }
        let prev = idx
            .checked_sub(1)
            .and_then(|p| tokens.get(p))
            .map(String::as_str);
        match prev {
            Some("recursive")
                if idx >= 2 && tokens.get(idx - 2).map(String::as_str) == Some("with") =>
            {
                defined_as_recursive_cte = true;
            }
            Some("from" | "join") => {}
            _ => return false,
        }
    }
    defined_as_recursive_cte
}

/// The terms a `SEARCH` constrains: `a=? AND b>?` in `… USING INDEX i (a=? AND b>?)`.
fn terms(detail: &str) -> Vec<&str> {
    let Some(open) = detail.rfind(" (") else {
        return Vec::new();
    };
    detail[open + 2..]
        .trim_end_matches(')')
        .split(" AND ")
        .collect()
}

/// The index a `SEARCH` uses, if it names one.
fn index_of(detail: &str) -> Option<&str> {
    let after = detail.split(" USING ").nth(1)?;
    let after = after
        .strip_prefix("COVERING INDEX ")
        .or_else(|| after.strip_prefix("INDEX "))?;
    after.split_whitespace().next()
}

/// Whether a `SEARCH` pins one row: equality on the whole of a unique key.
fn pins_one_row(connection: &Connection, detail: &str) -> rusqlite::Result<bool> {
    let table = target(detail);
    let equal = terms(detail);
    if !equal.iter().all(|term| term.ends_with("=?")) {
        return Ok(false);
    }
    if detail.contains("USING INTEGER PRIMARY KEY") {
        return Ok(true);
    }
    if detail.contains("USING PRIMARY KEY") {
        let mut statement = connection.prepare(&format!("PRAGMA table_info({table})"))?;
        let keys = statement
            .query_map([], |row| row.get::<_, i64>(5))?
            .filter_map(Result::ok)
            .filter(|position| *position > 0)
            .count();
        return Ok(keys == equal.len());
    }
    let Some(index) = index_of(detail) else {
        return Ok(false);
    };
    let equal_cols: std::collections::BTreeSet<&str> = equal
        .iter()
        .filter_map(|term| term.strip_suffix("=?"))
        .collect();
    let unique_indexes: Vec<String> = {
        let mut statement = connection.prepare(&format!("PRAGMA index_list({table})"))?;
        let rows: Vec<String> = statement
            .query_map([], |row| {
                Ok((row.get::<_, String>(1)?, row.get::<_, i64>(2)? == 1))
            })?
            .filter_map(Result::ok)
            .filter_map(|(name, unique)| unique.then_some(name))
            .collect();
        rows
    };
    if unique_indexes.iter().any(|name| name == index) {
        let columns = connection
            .prepare(&format!("PRAGMA index_info({index})"))?
            .query_map([], |row| row.get::<_, String>(2))?
            .count();
        if columns == equal.len() {
            return Ok(true);
        }
    }
    for unique_index in unique_indexes {
        let cols: Vec<String> = connection
            .prepare(&format!("PRAGMA index_info({unique_index})"))?
            .query_map([], |row| row.get::<_, String>(2))?
            .filter_map(Result::ok)
            .collect();
        if !cols.is_empty() && cols.iter().all(|col| equal_cols.contains(col.as_str())) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The constant `LIMIT` the statement ends with, if it is one.
fn constant_limit(sql: &str) -> Option<usize> {
    let upper = sql.to_ascii_uppercase();
    let at = upper.rfind("LIMIT")?;
    sql[at + 5..]
        .trim()
        .trim_end_matches(';')
        .trim()
        .parse()
        .ok()
}

/// What `plan` does that `read`'s shape forbids.
///
/// # Errors
/// What SQLite refuses while the gate inspects an index.
pub fn findings(
    connection: &Connection,
    read: &ReadDecl,
    plan: &[Line],
) -> rusqlite::Result<Vec<Finding>> {
    let allow_year_days_scan = allows_year_days_cte_scan(read);
    let mut found = Vec::new();
    for line in plan {
        if is_scan(&line.detail)
            && !(allow_year_days_scan && line.detail == "SCAN centraid_year_days")
        {
            found.push(Finding::Scan(line.detail.clone()));
        }
        if line.detail.contains("TEMP B-TREE") {
            found.push(Finding::TempBTree(line.detail.clone()));
        }
    }
    let searches: Vec<&Line> = plan.iter().filter(|line| is_search(&line.detail)).collect();
    let shape = |text: String| Finding::Shape(format!("{:?}: {text}", read.shape));
    match read.shape {
        Shape::ByKey => {
            if searches.is_empty() {
                found.push(shape("no SEARCH by a key".to_owned()));
            }
            for line in searches {
                if !pins_one_row(connection, &line.detail)? {
                    found.push(shape(format!(
                        "`{}` is not an equality on the whole of a unique key",
                        line.detail
                    )));
                }
            }
        }
        Shape::BoundedChild => {
            if read.bound == 0 || read.bound > MAX_PAGE {
                found.push(shape(format!(
                    "bound {} is not 1 to {MAX_PAGE}",
                    read.bound
                )));
            }
            match constant_limit(read.sql) {
                Some(limit) if limit == read.bound.saturating_add(1) => {}
                other => found.push(shape(format!(
                    "wants a constant LIMIT of its bound plus one ({}), found {other:?}",
                    read.bound.saturating_add(1)
                ))),
            }
            if !searches.first().is_some_and(|line| {
                terms(&line.detail)
                    .first()
                    .is_some_and(|t| t.ends_with("=?"))
            }) {
                found.push(shape(
                    "the first SEARCH does not lead with the parent's equality".to_owned(),
                ));
            }
        }
        Shape::Aggregate => {
            let lower = read.sql.to_ascii_lowercase();
            if !["count(", "sum(", "min(", "max("]
                .iter()
                .any(|call| lower.contains(call))
            {
                found.push(shape("takes no COUNT, SUM, MIN or MAX".to_owned()));
            }
            if read.bound == 0 {
                found.push(shape("declares no bound".to_owned()));
            }
        }
        Shape::PagedList => {
            if read.bound == 0 || read.bound > MAX_PAGE {
                found.push(shape(format!(
                    "page size {} is not 1 to {MAX_PAGE}",
                    read.bound
                )));
            }
            if read.cursor.is_empty() {
                found.push(shape("has no cursor".to_owned()));
            }
            if !read.sql.to_ascii_uppercase().contains("LIMIT :N") {
                found.push(shape("does not end in LIMIT :n".to_owned()));
            }
            for key in read.cursor {
                if !read.sql.contains(&format!(":{}", key.param)) {
                    found.push(shape(format!(
                        "its keyset predicate does not bind `:{}`",
                        key.param
                    )));
                }
            }
        }
    }
    Ok(found)
}

/// The query-plan allowlist (`contracts/ledgers/query-plans.json`): the reads allowed a scan or a
/// temp B-tree, each with its home and its reason, and a count that only shrinks.
#[derive(Debug, Clone, Default)]
pub struct Allowlist {
    /// The count the ledger states.
    pub allowed: usize,
    /// The reads it names.
    pub homes: Vec<String>,
}

impl Allowlist {
    /// The `pages` rows of the ledger under `root`.
    ///
    /// # Errors
    /// A ledger that cannot be read, or is not the shape this expects.
    pub fn load(root: &std::path::Path) -> Result<Self, String> {
        let path = root.join("contracts/ledgers/query-plans.json");
        let text = std::fs::read_to_string(&path)
            .map_err(|error| format!("{}: {error}", path.display()))?;
        let ledger: serde_json::Value =
            serde_json::from_str(&text).map_err(|error| error.to_string())?;
        let pages = &ledger["pages"];
        let allowed = pages["allowed"]
            .as_u64()
            .and_then(|count| usize::try_from(count).ok())
            .ok_or("pages.allowed is not a count")?;
        let homes = pages["entries"]
            .as_array()
            .ok_or("pages.entries is not a list")?
            .iter()
            .map(|entry| {
                let home = entry["home"].as_str().ok_or("an entry has no home")?;
                entry["reason"]
                    .as_str()
                    .filter(|reason| !reason.trim().is_empty())
                    .ok_or_else(|| format!("{home} has no reason"))?;
                Ok(home.to_owned())
            })
            .collect::<Result<_, String>>()?;
        Ok(Self { allowed, homes })
    }

    /// Whether `read` is excused a scan or a temp B-tree.
    #[must_use]
    pub fn excuses(&self, read: &str) -> bool {
        self.homes.iter().any(|home| home == read)
    }
}
