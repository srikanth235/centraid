use crate::error::Result;
use rusqlite::{Connection, params};
use std::collections::BTreeSet;

pub const CANDIDATE_LIMIT: usize = 2_048;

#[derive(Debug, Default, Clone, Copy)]
pub struct Words {
    _private: (),
}

impl Words {
    pub fn has_prefix_in(&self, connection: &Connection, prefix: &str, mask: i64) -> Result<bool> {
        if prefix.is_empty() {
            return Ok(false);
        }
        let upper = prefix_upper_bound(prefix).unwrap_or_else(|| format!("{prefix}\u{10ffff}"));
        Ok(connection.prepare_cached("SELECT EXISTS(SELECT 1 FROM search_lexicon WHERE term>=?1 AND term<?2 AND kind_mask & ?3 != 0)")?.query_row(params![prefix,upper,mask],|r|r.get(0))?)
    }
    pub fn docs_in(&self, connection: &Connection, term: &str, mask: i64) -> Result<u64> {
        Ok(connection
            .prepare_cached(
                "SELECT sum(docs) FROM search_lexicon_kind WHERE term=?1 AND kind_mask & ?2 != 0",
            )?
            .query_row(params![term, mask], |r| r.get::<_, Option<i64>>(0))?
            .unwrap_or(0) as u64)
    }
    pub fn candidates(
        &self,
        connection: &Connection,
        folded: &str,
        mask: i64,
    ) -> Result<Vec<(String, u64)>> {
        let chars: Vec<_> = folded.chars().collect();
        if chars.len() < 3 {
            return Ok(Vec::new());
        }
        let grams = chars
            .windows(3)
            .map(|w| format!("\"{}\"", w.iter().collect::<String>().replace('"', "\"\"")))
            .collect::<Vec<_>>()
            .join(" OR ");
        let kinds = crate::index::SEARCHABLE
            .iter()
            .filter(|k| crate::index::kind_mask(**k) & mask != 0)
            .map(|k| format!("\"k_{}|\"", k.as_str()))
            .collect::<Vec<_>>()
            .join(" OR ");
        if kinds.is_empty() {
            return Ok(Vec::new());
        }
        let expression = format!("text:({grams}) AND kind:({kinds})");
        let scoped_docs = "(SELECT sum(docs) FROM search_lexicon_kind k WHERE k.term=l.term AND k.kind_mask & ?2 != 0)";
        let sql = format!(
            "SELECT l.term,{scoped_docs} FROM search_gram g JOIN search_lexicon l ON l.rowid=-g.rowid WHERE search_gram MATCH ?1 AND g.rowid<0 AND l.kind_mask & ?2 != 0 ORDER BY g.rank LIMIT ?3"
        );
        let grams = connection
            .prepare_cached(&sql)?
            .query_map(params![expression, mask, CANDIDATE_LIMIT as i64], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? as u64))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut found = Vec::new();
        if (4..=5).contains(&chars.len()) {
            let mut edits = one_edit_candidates(&chars);
            edits.insert(chars.iter().take(2).collect());
            let mut values = vec![rusqlite::types::Value::Integer(mask)];
            let mut ranges = Vec::new();
            for word in edits {
                let upper =
                    prefix_upper_bound(&word).unwrap_or_else(|| format!("{word}\u{10ffff}"));
                let at = values.len() + 1;
                values.push(word.into());
                values.push(upper.into());
                ranges.push(format!("(l.term>=?{at} AND l.term<?{})", at + 1));
            }
            let ranges = ranges.join(" OR ");
            let sql = format!(
                "SELECT l.term,(SELECT sum(docs) FROM search_lexicon_kind k WHERE k.term=l.term AND k.kind_mask & ?1 != 0) FROM search_lexicon l WHERE l.kind_mask & ?1 != 0 AND ({ranges}) LIMIT {CANDIDATE_LIMIT}"
            );
            found = connection
                .prepare_cached(&sql)?
                .query_map(rusqlite::params_from_iter(&values), |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? as u64))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
        }
        let mut seen = found
            .iter()
            .map(|(w, _)| w.clone())
            .collect::<BTreeSet<_>>();
        for (word, docs) in grams {
            if seen.insert(word.clone()) {
                found.push((word, docs));
            }
        }
        found.truncate(CANDIDATE_LIMIT);
        Ok(found)
    }
}

fn one_edit_candidates(chars: &[char]) -> BTreeSet<String> {
    let mut words = BTreeSet::new();
    for at in 0..chars.len() {
        let mut removed = chars.to_vec();
        removed.remove(at);
        words.insert(removed.into_iter().collect());
        if at + 1 < chars.len() {
            let mut swapped = chars.to_vec();
            swapped.swap(at, at + 1);
            words.insert(swapped.into_iter().collect());
        }
        for letter in 'a'..='z' {
            let mut changed = chars.to_vec();
            changed[at] = letter;
            words.insert(changed.into_iter().collect());
        }
    }
    for at in 0..=chars.len() {
        for letter in 'a'..='z' {
            let mut added = chars.to_vec();
            added.insert(at, letter);
            words.insert(added.into_iter().collect());
        }
    }
    words
}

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
                assert!(words.has_prefix_in(connection, "zepp", i64::MAX)?);
                assert!(!words.has_prefix_in(connection, "zzzz", i64::MAX)?);
                assert_eq!(words.docs_in(connection, "zeppelin", i64::MAX)?, 1);
                assert_eq!(words.docs_in(connection, "zepp", i64::MAX)?, 0);

                let same = words.candidates(connection, "budegt", i64::MAX)?;
                assert!(same.iter().any(|(w, d)| w == "budget" && *d == 1));

                let other = words.candidates(connection, "gudget", i64::MAX)?;
                assert!(other.iter().any(|(w, d)| w == "budget" && *d == 1));

                let inside = words.candidates(connection, "screen", i64::MAX)?;
                assert!(inside.iter().any(|(w, d)| w == "sunscreen" && *d == 1));
                Ok(())
            })
            .expect("reads");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
