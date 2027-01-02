//! FTS5 terms are quoted so member-typed operators stay literal. A camel-case word can
//! match its folded original or its separately written parts.

use centraid_domain::spelling::MAX_WORDS;
use centraid_ontology::text::{search_word_groups, segmented};

use crate::SearchError;

pub const MAX_MATCH_TOKENS: usize = MAX_WORDS;

// One-letter prefixes merge too many postings; segmented scripts retain exact unigrams.
pub const MIN_WORD_LETTERS: usize = 2;

fn prefix(word: &str) -> String {
    let suffix = if word.chars().count() >= MIN_WORD_LETTERS {
        "*"
    } else {
        ""
    };
    format!("\"{word}\"{suffix}")
}

fn compile(query: &str, any_word: bool) -> Result<String, SearchError> {
    let mut remaining = MAX_MATCH_TOKENS;
    let mut groups = Vec::new();
    let mut searchable = false;
    let mut has_parts = false;
    for (whole, parts) in search_word_groups(query) {
        searchable |= whole.chars().count() >= MIN_WORD_LETTERS || whole.chars().any(segmented);
        let word = prefix(&whole);
        remaining -= 1;
        if parts.is_empty() || parts.len() > remaining {
            groups.push(word);
        } else {
            remaining -= parts.len();
            has_parts = true;
            let parts = parts.iter().map(|part| prefix(part)).collect::<Vec<_>>();
            if any_word {
                groups.push(word);
                groups.extend(parts);
            } else {
                groups.push(format!("({word} OR ({}))", parts.join(" ")));
            }
        }
        if remaining == 0 {
            break;
        }
    }
    if !searchable {
        return Err(SearchError::NoSearchableWords {
            query: query.to_owned(),
        });
    }
    Ok(if any_word {
        groups.join(" OR ")
    } else if has_parts {
        // FTS5 requires an explicit AND beside a parenthesized expression.
        groups.join(" AND ")
    } else {
        groups.join(" ")
    })
}

/// The one letter or digit a query is, folded as titles are. It is too short for the word index;
/// the titles' own index answers it.
#[must_use]
pub fn one_letter(query: &str) -> Option<String> {
    let folded = centraid_ontology::text::fold_like_index(query.trim());
    let mut letters = folded.chars();
    match (letters.next(), letters.next()) {
        (Some(letter), None) if letter.is_alphanumeric() && !segmented(letter) => Some(folded),
        _ => None,
    }
}

pub(crate) fn tag_prefix(query: &str) -> Option<String> {
    query
        .trim()
        .strip_prefix('#')
        .map(centraid_vault::model::fold_label)
        .filter(|prefix| !prefix.is_empty())
}

pub fn match_expression(query: &str) -> Result<String, SearchError> {
    let expression = compile(query, false)?;
    Ok(match phone_digits(query) {
        Some(digits) => format!("({expression}) OR \"{digits}\"*"),
        None => expression,
    })
}

pub fn disjunctive_expression(query: &str) -> Result<String, SearchError> {
    compile(query, true)
}

/// The digits of a query that reads as a telephone number: only digits and the
/// punctuation a number is written with, at least two groups of digits (one
/// group is already one word) and [`centraid_vault::index::MIN_PHONE_DIGITS`]
/// digits in all, so a date or a pair of small numbers is not read as one.
fn phone_digits(query: &str) -> Option<String> {
    let written_as_a_number = query
        .chars()
        .all(|letter| letter.is_ascii_digit() || " -().+".contains(letter));
    let digits: String = query.chars().filter(char::is_ascii_digit).collect();
    let groups = query
        .split(|letter: char| !letter.is_ascii_digit())
        .filter(|group| !group.is_empty())
        .count();
    (written_as_a_number && groups >= 2 && digits.len() >= centraid_vault::index::MIN_PHONE_DIGITS)
        .then_some(digits)
}

/// The same words, required to be in the TITLE: FTS5's column filter over the
/// whole group, `{title} : ("a"* "b"*)`.
///
/// # Errors
///
/// As [`match_expression`].
pub fn title_expression(query: &str) -> Result<String, SearchError> {
    Ok(format!("{{title}} : ({})", match_expression(query)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_word_becomes_a_quoted_prefix_phrase() {
        assert_eq!(
            match_expression("budget cabin").unwrap(),
            "\"budget\"* \"cabin\"*"
        );
    }

    #[test]
    fn camel_case_searches_both_the_whole_word_and_its_parts_in_fts() {
        let db = rusqlite::Connection::open_in_memory().expect("database");
        db.execute_batch("CREATE VIRTUAL TABLE docs USING fts5(body);")
            .expect("index");
        for body in [
            "HDFCBank report",
            "hdfcbank report",
            "hdfc bank report",
            "bank report",
            "HDFCBank",
        ] {
            db.execute(
                "INSERT INTO docs(body) VALUES (?1)",
                [centraid_ontology::text::search_text(body)],
            )
            .expect("index body");
        }
        let mut statement = db
            .prepare("SELECT rowid FROM docs WHERE docs MATCH ?1 ORDER BY rowid")
            .expect("statement");
        for (query, expected) in [
            ("HDFCBank report", vec![1, 2, 3]),
            ("hdfcbank report", vec![1, 2]),
            ("hdfc bank report", vec![1, 3]),
        ] {
            let ids = statement
                .query_map([match_expression(query).expect("expression")], |row| {
                    row.get::<_, i64>(0)
                })
                .expect("search")
                .collect::<rusqlite::Result<Vec<_>>>()
                .expect("rows");
            assert_eq!(ids, expected, "{query}");
        }
        assert_eq!(
            disjunctive_expression("HDFCBank 王").expect("expression"),
            "\"hdfcbank\"* OR \"hdfc\"* OR \"bank\"* OR \"王\""
        );
    }

    /// The security half: an operator a member typed is a WORD.
    #[test]
    fn fts_operators_in_member_text_stay_literals() {
        assert_eq!(
            match_expression("dinner OR password").unwrap(),
            "\"dinner\"* \"or\"* \"password\"*"
        );
        assert_eq!(match_expression("-secret").unwrap(), "\"secret\"*");
        // An embedded quote cannot close the phrase, because it is removed.
        assert_eq!(match_expression("a\"bc").unwrap(), "\"a\" \"bc\"*");
    }

    #[test]
    fn a_query_of_one_character_words_is_the_empty_query() {
        for query in ["a", "a b", "  x ", "a ---", "é", "7"] {
            assert!(
                matches!(
                    match_expression(query),
                    Err(SearchError::NoSearchableWords { .. })
                ),
                "{query:?}"
            );
        }
        // One word of two letters is a search, and so is a long word beside a short.
        assert_eq!(match_expression("ca").unwrap(), "\"ca\"*");
        assert_eq!(match_expression("a bc").unwrap(), "\"a\" \"bc\"*");
        assert_eq!(match_expression("bc d").unwrap(), "\"bc\"* \"d\"");
    }

    #[test]
    fn a_number_typed_with_its_punctuation_is_also_its_digits() {
        assert_eq!(
            match_expression("555 1234").unwrap(),
            "(\"555\"* \"1234\"*) OR \"5551234\"*"
        );
        assert_eq!(
            match_expression("+1 (555) 123-4567").unwrap(),
            "(\"1\" \"555\"* \"123\"* \"4567\"*) OR \"15551234567\"*"
        );
        // One group is one word already; a date or small numbers are not numbers.
        assert_eq!(match_expression("5551234").unwrap(), "\"5551234\"*");
        assert_eq!(match_expression("12 03").unwrap(), "\"12\"* \"03\"*");
        assert_eq!(match_expression("555 abc").unwrap(), "\"555\"* \"abc\"*");
    }

    #[test]
    fn the_title_expression_filters_the_group_to_the_title_column() {
        assert_eq!(
            title_expression("budget cabin").unwrap(),
            "{title} : (\"budget\"* \"cabin\"*)"
        );
        assert!(title_expression("a").is_err());
    }

    #[test]
    fn a_token_with_no_letter_or_digit_is_dropped_rather_than_emitted_empty() {
        assert_eq!(match_expression("--- rent").unwrap(), "\"rent\"*");
    }

    #[test]
    fn a_query_with_nothing_searchable_is_a_refusal_not_an_empty_page() {
        assert!(matches!(
            match_expression("   "),
            Err(SearchError::NoSearchableWords { .. })
        ));
        assert!(matches!(
            match_expression("--- ***"),
            Err(SearchError::NoSearchableWords { .. })
        ));
    }

    #[test]
    fn the_token_cap_is_v0s_sixteen() {
        let long = (0..40)
            .map(|index| format!("w{index}"))
            .collect::<Vec<String>>()
            .join(" ");
        let compiled = match_expression(&long).unwrap();
        assert_eq!(compiled.split(' ').count(), MAX_MATCH_TOKENS);
    }

    /// Non-ASCII words are words: `char::is_alphanumeric` is Unicode-aware, the
    /// same property v0's `\p{L}\p{N}` class has.
    #[test]
    fn a_non_ascii_word_survives() {
        assert_eq!(match_expression("café Ω").unwrap(), "\"cafe\"* \"ω\"");
    }
}
