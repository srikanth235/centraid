//! Bounded vocabulary queries against `ix.search_vocab` (`fts5vocab`).
//!
//! Replaces the old `search_word` table and in-memory 150k-word cache with direct,
//! `LIMIT`-bounded prefix and pattern queries against FTS5's own vocabulary table.

use std::collections::HashSet;

use rusqlite::{Connection, OptionalExtension};

use crate::error::Result;

/// Upper bound on rows read per vocabulary query.
pub const CANDIDATE_LIMIT: usize = 2_048;

/// Stateless handle for bounded queries against `ix.search_vocab`.
#[derive(Debug, Default, Clone, Copy)]
pub struct Words {
    _private: (),
}

impl Words {
    /// Whether any live document in `ix.search_vocab` holds a term starting with `prefix`.
    ///
    /// # Errors
    /// SQLite's refusal.
    pub fn has_prefix(&self, connection: &Connection, prefix: &str) -> Result<bool> {
        if prefix.is_empty() {
            return Ok(false);
        }
        let found: bool = match prefix_upper_bound(prefix) {
            Some(upper) => connection
                .prepare_cached(
                    "SELECT EXISTS (
                       SELECT 1 FROM ix.search_vocab
                        WHERE term >= ?1 AND term < ?2 AND doc > 0
                        LIMIT 1
                     )",
                )?
                .query_row(rusqlite::params![prefix, upper], |row| row.get(0))?,
            None => connection
                .prepare_cached(
                    "SELECT EXISTS (
                       SELECT 1 FROM ix.search_vocab
                        WHERE term >= ?1 AND doc > 0
                        LIMIT 1
                     )",
                )?
                .query_row([prefix], |row| row.get(0))?,
        };
        Ok(found)
    }

    /// Number of live documents holding the exact whole word `term` (0 if absent).
    ///
    /// # Errors
    /// SQLite's refusal.
    pub fn docs_of(&self, connection: &Connection, term: &str) -> Result<u64> {
        let docs: Option<i64> = connection
            .prepare_cached("SELECT doc FROM ix.search_vocab WHERE term = ?1")?
            .query_row([term], |row| row.get(0))
            .optional()?;
        Ok(u64::try_from(docs.unwrap_or(0)).unwrap_or(0))
    }

    /// Bounded `(term, doc)` candidates from `ix.search_vocab` that share `folded`'s first
    /// character and could be within one edit of `folded` (or a prefix of it).
    ///
    /// # Errors
    /// SQLite's refusal.
    pub fn close_same_first(
        &self,
        connection: &Connection,
        folded: &str,
    ) -> Result<Vec<(String, u64)>> {
        let chars: Vec<char> = folded.chars().collect();
        if chars.len() < 3 {
            return Ok(Vec::new());
        }
        let mut seen = HashSet::new();
        let mut out = Vec::new();

        // Edits at position >= 2 keep the first two characters.
        let p01: String = chars[..2].iter().collect();
        query_prefix(connection, &p01, &mut seen, &mut out)?;

        // Deleting chars[1] or swapping chars[1] and chars[2] starts with (chars[0], chars[2]).
        if chars[2] != chars[1] {
            let p02: String = [chars[0], chars[2]].into_iter().collect();
            query_prefix(connection, &p02, &mut seen, &mut out)?;
        }

        // Substituting chars[1] or inserting before chars[1] keeps chars[0] and matches one of
        // two GLOB patterns within the chars[0] B-tree range.
        let first: String = std::iter::once(chars[0]).collect();
        let tail1: String = chars[1..].iter().collect();
        let tail2: String = chars[2..].iter().collect();
        let sub1 = format!("{first}?{tail2}*");
        let ins1 = format!("{first}?{tail1}*");
        query_range_glob(connection, &first, &sub1, &ins1, &mut seen, &mut out)?;

        Ok(out)
    }

    /// Bounded `(term, doc)` candidates from `ix.search_vocab` whose first character differs from
    /// `folded`'s and could be within one edit of `folded` (or a prefix of it).
    ///
    /// # Errors
    /// SQLite's refusal.
    pub fn close_other_first(
        &self,
        connection: &Connection,
        folded: &str,
    ) -> Result<Vec<(String, u64)>> {
        let chars: Vec<char> = folded.chars().collect();
        if chars.len() < 3 {
            return Ok(Vec::new());
        }
        let mut seen = HashSet::new();
        let mut out = Vec::new();

        let tail1: String = chars[1..].iter().collect();
        let tail2: String = chars[2..].iter().collect();

        // Deleting chars[0] starts with tail1.
        query_prefix(connection, &tail1, &mut seen, &mut out)?;

        // Swapping chars[0] and chars[1] starts with chars[1], chars[0], tail2.
        if chars[0] != chars[1] {
            let swap01 = format!("{}{}{tail2}", chars[1], chars[0]);
            query_prefix(connection, &swap01, &mut seen, &mut out)?;
        }

        // Substituting chars[0] or inserting before chars[0].
        let sub0 = format!("?{tail1}*");
        let ins0 = format!("?{folded}*");
        let limit = i64::try_from(CANDIDATE_LIMIT).unwrap_or(i64::MAX);
        let mut statement = connection.prepare_cached(
            "SELECT term, doc FROM ix.search_vocab
              WHERE doc > 0 AND (term GLOB ?1 OR term GLOB ?2)
              LIMIT ?3",
        )?;
        let rows = statement
            .query_map(rusqlite::params![sub0, ins0, limit], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        push_unique(rows, &mut seen, &mut out);

        Ok(out)
    }

    /// Bounded `(term, doc)` candidates from `ix.search_vocab` that are longer than `fragment`,
    /// contain it, and do not start with it.
    ///
    /// # Errors
    /// SQLite's refusal.
    pub fn containing(
        &self,
        connection: &Connection,
        fragment: &str,
    ) -> Result<Vec<(String, u64)>> {
        if fragment.is_empty() {
            return Ok(Vec::new());
        }
        let pattern = format!("*{fragment}*");
        let min_len = i64::try_from(fragment.chars().count()).unwrap_or(i64::MAX);
        let limit = i64::try_from(CANDIDATE_LIMIT).unwrap_or(i64::MAX);
        let mut statement = connection.prepare_cached(
            "SELECT term, doc FROM ix.search_vocab
              WHERE doc > 0 AND term GLOB ?1 AND length(term) > ?2
              LIMIT ?3",
        )?;
        let rows = statement
            .query_map(rusqlite::params![pattern, min_len, limit], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows
            .into_iter()
            .filter(|(term, _)| !term.starts_with(fragment))
            .map(|(term, doc)| (term, u64::try_from(doc).unwrap_or(0)))
            .collect())
    }
}

fn query_prefix(
    connection: &Connection,
    prefix: &str,
    seen: &mut HashSet<String>,
    out: &mut Vec<(String, u64)>,
) -> Result<()> {
    let limit = i64::try_from(CANDIDATE_LIMIT).unwrap_or(i64::MAX);
    let rows = match prefix_upper_bound(prefix) {
        Some(upper) => connection
            .prepare_cached(
                "SELECT term, doc FROM ix.search_vocab
                  WHERE term >= ?1 AND term < ?2 AND doc > 0
                  LIMIT ?3",
            )?
            .query_map(rusqlite::params![prefix, upper, limit], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?,
        None => connection
            .prepare_cached(
                "SELECT term, doc FROM ix.search_vocab
                  WHERE term >= ?1 AND doc > 0
                  LIMIT ?2",
            )?
            .query_map(rusqlite::params![prefix, limit], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?,
    };
    push_unique(rows, seen, out);
    Ok(())
}

fn query_range_glob(
    connection: &Connection,
    prefix: &str,
    glob_a: &str,
    glob_b: &str,
    seen: &mut HashSet<String>,
    out: &mut Vec<(String, u64)>,
) -> Result<()> {
    let limit = i64::try_from(CANDIDATE_LIMIT).unwrap_or(i64::MAX);
    let rows = match prefix_upper_bound(prefix) {
        Some(upper) => connection
            .prepare_cached(
                "SELECT term, doc FROM ix.search_vocab
                  WHERE term >= ?1 AND term < ?2 AND doc > 0
                    AND (term GLOB ?3 OR term GLOB ?4)
                  LIMIT ?5",
            )?
            .query_map(
                rusqlite::params![prefix, upper, glob_a, glob_b, limit],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)),
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?,
        None => connection
            .prepare_cached(
                "SELECT term, doc FROM ix.search_vocab
                  WHERE term >= ?1 AND doc > 0
                    AND (term GLOB ?2 OR term GLOB ?3)
                  LIMIT ?4",
            )?
            .query_map(rusqlite::params![prefix, glob_a, glob_b, limit], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?,
    };
    push_unique(rows, seen, out);
    Ok(())
}

fn push_unique(rows: Vec<(String, i64)>, seen: &mut HashSet<String>, out: &mut Vec<(String, u64)>) {
    for (term, doc) in rows {
        if seen.insert(term.clone()) {
            out.push((term, u64::try_from(doc).unwrap_or(0)));
        }
    }
}

/// Exclusive UTF-8 upper bound for a prefix range scan (`term >= prefix AND term < upper`).
fn prefix_upper_bound(prefix: &str) -> Option<String> {
    let mut chars: Vec<char> = prefix.chars().collect();
    while let Some(last) = chars.pop() {
        let next = next_scalar(last);
        if let Some(ch) = next {
            chars.push(ch);
            return Some(chars.into_iter().collect());
        }
    }
    None
}

fn next_scalar(ch: char) -> Option<char> {
    let code = u32::from(ch);
    let candidate = if code == 0xD7FF {
        0xE000
    } else {
        code.checked_add(1)?
    };
    char::from_u32(candidate)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefix_upper_bound_increments_last_character() {
        assert_eq!(prefix_upper_bound("budg").as_deref(), Some("budh"));
        assert_eq!(prefix_upper_bound("b").as_deref(), Some("c"));
        assert_eq!(prefix_upper_bound(""), None);
    }

    #[test]
    fn a_vault_queries_its_live_vocabulary_directly() {
        let dir = centraid_ontology::scratch::scratch_dir();
        std::fs::create_dir_all(&dir).expect("a scratch directory");
        let vault = crate::Vault::create(dir.join("vault.db")).expect("a vault");
        vault.found("Test", "Test Owner").expect("founded");
        vault
            .commit(|tx| {
                tx.insert_entity(
                    &crate::test_ids::uuid(1),
                    crate::model::Kind::Note,
                    "Zeppelin",
                    "2026-03-01T09:00:00.000Z",
                )?;
                let note_id = crate::id::parse_id_bytes(&crate::test_ids::uuid(1))?;
                tx.connection().execute(
                    "INSERT INTO note (id, body) VALUES (?1, 'hangar sunscreen budget')",
                    [note_id.as_slice()],
                )?;
                Ok(())
            })
            .expect("commits");

        vault
            .read(|connection| {
                let words = vault.words();
                assert!(words.has_prefix(connection, "zepp")?);
                assert!(!words.has_prefix(connection, "zzzz")?);
                assert_eq!(words.docs_of(connection, "zeppelin")?, 1);
                assert_eq!(words.docs_of(connection, "zepp")?, 0);

                let same = words.close_same_first(connection, "budegt")?;
                assert!(same.iter().any(|(w, d)| w == "budget" && *d == 1));

                let other = words.close_other_first(connection, "gudget")?;
                assert!(other.iter().any(|(w, d)| w == "budget" && *d == 1));

                let inside = words.containing(connection, "screen")?;
                assert!(inside.iter().any(|(w, d)| w == "sunscreen" && *d == 1));
                Ok(())
            })
            .expect("reads");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
