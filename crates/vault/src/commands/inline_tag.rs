//! A note's `#tags`: the one reading of them, shared by the import, the save that makes a chip of
//! each, and the tag screen's rename, merge and delete.
//!
//! `#tag` is a hash with a letter or `_` straight after it, at the start of a line or after a space,
//! `(` or `,`; `# Heading` (hash, space) and a hash in a fenced block or an inline code span are
//! not tags. A label of several words is written with hyphens (`#road-trip`), and a hyphen or an
//! underscore reads as a space when labels are compared ([`crate::model::fold_label`]).

use crate::model::fold_label;

/// The longest a tag label may be (the vault's own ceiling for a label).
pub const TAG_MAX: usize = 60;

/// One `#tag` in a text: its byte range (the hash included) and its label.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub label: String,
}

fn is_tag_char(c: char) -> bool {
    c.is_alphanumeric()
        || unicode_normalization::char::is_combining_mark(c)
        || matches!(c, '_' | '-' | '/')
}

pub(crate) fn clean(raw: &str) -> String {
    raw.trim()
        .trim_start_matches('#')
        .chars()
        .take(TAG_MAX)
        .collect::<String>()
        .trim()
        .to_owned()
}

/// Every `#tag` of `body` outside a fenced block and an inline code span, in order.
#[must_use]
pub fn spans(body: &str) -> Vec<Span> {
    let mut out = Vec::new();
    let mut fenced = false;
    let mut base = 0;
    for line in body.split_inclusive('\n') {
        let line_base = base;
        base += line.len();
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fenced = !fenced;
            continue;
        }
        if fenced {
            continue;
        }
        let chars: Vec<(usize, char)> = line.char_indices().collect();
        let mut in_code = false;
        let mut i = 0;
        while i < chars.len() {
            let (at, c) = chars[i];
            if c == '`' {
                in_code = !in_code;
            } else if c == '#'
                && !in_code
                && (i == 0 || chars[i - 1].1.is_whitespace() || matches!(chars[i - 1].1, '(' | ','))
                && chars
                    .get(i + 1)
                    .is_some_and(|(_, n)| n.is_alphabetic() || *n == '_')
            {
                let mut j = i + 1;
                while j < chars.len() && is_tag_char(chars[j].1) {
                    j += 1;
                }
                let word: String = chars[i + 1..j].iter().map(|(_, c)| *c).collect();
                let word = word.trim_end_matches(['/', '-']);
                let label = clean(word);
                if !fold_label(&label).is_empty() {
                    let end = at + 1 + word.len();
                    out.push(Span {
                        start: line_base + at,
                        end: line_base + end,
                        label,
                    });
                }
                i = j;
                continue;
            }
            i += 1;
        }
    }
    out
}

/// The labels of `body`'s `#tags`, one per tag (the first spelling), in order.
#[must_use]
pub fn labels(body: &str) -> Vec<String> {
    let mut seen = std::collections::BTreeSet::new();
    spans(body)
        .into_iter()
        .filter(|span| seen.insert(fold_label(&span.label)))
        .map(|span| span.label)
        .collect()
}

/// The tag still being typed: the one that ends `body` with the caret right after it, and that no
/// finished tag of the same name has already counted. A space, punctuation or a new line finishes it.
#[must_use]
pub fn unfinished(body: &str, caret: usize) -> Option<String> {
    let all = spans(body);
    let (last, earlier) = all.split_last()?;
    let key = fold_label(&last.label);
    (last.end == body.len()
        && last.end == caret
        && !earlier.iter().any(|span| fold_label(&span.label) == key))
    .then(|| last.label.clone())
}

/// `label` as it is written in a text: its words joined by hyphens.
#[must_use]
pub fn written(label: &str) -> String {
    label.split_whitespace().collect::<Vec<_>>().join("-")
}

/// `body` with every `#tag` named `label` replaced by `#to` (or taken out when `to` is `None`).
#[must_use]
pub fn retag(body: &str, label: &str, to: Option<&str>) -> String {
    let key = fold_label(label);
    let said: Vec<Span> = spans(body)
        .into_iter()
        .filter(|span| fold_label(&span.label) == key)
        .collect();
    let mut out = body.to_owned();
    for span in said.iter().rev() {
        match to {
            Some(to) => out.replace_range(span.start..span.end, &format!("#{}", written(to))),
            None => {
                let mut start = span.start;
                let mut end = span.end;
                if out[..start].ends_with(' ') {
                    start -= 1;
                } else if out[end..].starts_with(' ') {
                    end += 1;
                }
                out.replace_range(start..end, "");
            }
        }
    }
    if to.is_none() && !said.is_empty() {
        out.truncate(out.trim_end_matches([' ', '\n']).len());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hash_and_a_space_is_a_heading_and_a_hash_and_a_letter_is_a_tag() {
        assert_eq!(
            labels("# Heading\nbody #work and #Road-trip"),
            ["work", "Road-trip"]
        );
        assert!(labels("# Heading\n#1 and a#b and `#code`").is_empty());
        assert!(labels("```\n#fenced\n```").is_empty());
    }

    #[test]
    fn a_tag_is_unfinished_only_at_the_caret_at_the_end_of_the_text() {
        assert_eq!(unfinished("Trip #tr", 8).as_deref(), Some("tr"));
        assert_eq!(unfinished("Trip #tr ", 9), None);
        assert_eq!(unfinished("Trip #tr.", 9), None);
        assert_eq!(unfinished("Trip #tr\n", 9), None);
        assert_eq!(unfinished("Trip #tr", 3), None);
        assert_eq!(unfinished("#tr and #Tr", 11), None);
        assert_eq!(unfinished("Trip", 4), None);
    }

    #[test]
    fn a_text_loses_and_renames_a_tag() {
        assert_eq!(retag("a #work b\n#Work", "work", None), "a b");
        assert_eq!(retag("a b\n", "work", None), "a b\n");
        assert_eq!(
            retag("a #work b", "work", Some("job done")),
            "a #job-done b"
        );
    }
}
