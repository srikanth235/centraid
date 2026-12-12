use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use anyhow::{Context as _, Result, ensure};
use syn::parse::{Parse, ParseStream};
use syn::punctuated::Punctuated;
use syn::visit::{self, Visit};

use crate::rules::RuleReport;

const POLICY: &str = "copy/catalogue-policy.json";

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct CopyPolicy {
    banned_fillers: Vec<String>,
    suffix_word_caps: BTreeMap<String, usize>,
    error_key_words: Vec<String>,
    error_word_cap: usize,
}

impl CopyPolicy {
    fn parse(source: &str) -> Result<Self> {
        let policy: Self = serde_json::from_str(source).context("parse catalogue copy policy")?;
        ensure!(!policy.banned_fillers.is_empty(), "no banned fillers");
        ensure!(!policy.suffix_word_caps.is_empty(), "no suffix word caps");
        ensure!(!policy.error_key_words.is_empty(), "no error key words");
        let mut seen = BTreeSet::new();
        for phrase in &policy.banned_fillers {
            ensure!(!phrase.trim().is_empty(), "empty banned filler");
            ensure!(
                seen.insert(normalize_phrase(phrase)),
                "duplicate banned filler {phrase}"
            );
        }
        for (suffix, cap) in &policy.suffix_word_caps {
            ensure!(
                suffix.starts_with('_') && suffix.len() > 1 && *cap > 0,
                "invalid suffix word cap {suffix}"
            );
        }
        ensure!(policy.error_word_cap > 0, "invalid error word cap");
        ensure!(
            policy.error_key_words.iter().all(|word| !word.is_empty()),
            "empty error key word"
        );
        Ok(policy)
    }

    fn cap(&self, key: &str) -> Option<usize> {
        let key = key.to_ascii_lowercase();
        self.suffix_word_caps
            .iter()
            .filter(|(suffix, _)| key.ends_with(suffix.as_str()))
            .map(|(_, cap)| *cap)
            .chain(
                key.split('_')
                    .any(|part| self.error_key_words.iter().any(|word| word == part))
                    .then_some(self.error_word_cap),
            )
            .min()
    }
}

struct CatalogueRow {
    key: syn::Ident,
    values: Vec<syn::LitStr>,
}

struct Catalogue(Vec<CatalogueRow>);

impl Parse for Catalogue {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let mut rows = Vec::new();
        while !input.is_empty() {
            let kind: syn::Ident = input.parse()?;
            if kind != "plain" && kind != "counted" {
                return Err(syn::Error::new(
                    kind.span(),
                    "expected plain or counted catalogue row",
                ));
            }
            let key = input.parse()?;
            input.parse::<syn::Token![=]>()?;
            let slots;
            syn::parenthesized!(slots in input);
            let values = Punctuated::<syn::LitStr, syn::Token![,]>::parse_terminated(&slots)?;
            if values.len() != 2 {
                return Err(slots.error("catalogue row must contain both plural slots"));
            }
            input.parse::<syn::Token![;]>()?;
            rows.push(CatalogueRow {
                key,
                values: values.into_iter().collect(),
            });
        }
        Ok(Self(rows))
    }
}

#[derive(Default)]
struct Catalogues {
    rows: Vec<CatalogueRow>,
    errors: Vec<syn::Error>,
}

impl<'ast> Visit<'ast> for Catalogues {
    fn visit_macro(&mut self, node: &'ast syn::Macro) {
        if node.path.is_ident("catalog") {
            match syn::parse2::<Catalogue>(node.tokens.clone()) {
                Ok(catalogue) => self.rows.extend(catalogue.0),
                Err(error) => self.errors.push(error),
            }
        } else {
            visit::visit_macro(self, node);
        }
    }
}

fn normalize_phrase(value: &str) -> String {
    value
        .to_lowercase()
        .replace(['’', '‘'], "'")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn contains_phrase(text: &str, phrase: &str) -> bool {
    let text = normalize_phrase(text);
    let phrase = normalize_phrase(phrase);
    text.match_indices(&phrase).any(|(start, _)| {
        let end = start + phrase.len();
        !text[..start]
            .chars()
            .next_back()
            .is_some_and(|ch| ch.is_alphanumeric() || ch == '_')
            && !text[end..]
                .chars()
                .next()
                .is_some_and(|ch| ch.is_alphanumeric() || ch == '_')
    })
}

fn word_count(text: &str) -> usize {
    let mut normalized = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('{') {
        normalized.push_str(&rest[..start]);
        let Some(end) = rest[start..].find('}') else {
            normalized.push_str(&rest[start..]);
            rest = "";
            break;
        };
        normalized.push('x');
        rest = &rest[start + end + 1..];
    }
    normalized.push_str(rest);
    normalized.split_whitespace().count()
}

fn source_findings(file: &str, source: &str, policy: &CopyPolicy) -> Vec<String> {
    let parsed = match syn::parse_file(source) {
        Ok(parsed) => parsed,
        Err(error) => {
            return vec![format!(
                "{file}:{}: cannot parse catalogue: {error}",
                error.span().start().line
            )];
        }
    };
    let mut catalogues = Catalogues::default();
    catalogues.visit_file(&parsed);
    let mut findings = catalogues
        .errors
        .iter()
        .map(|error| {
            format!(
                "{file}:{}: cannot parse catalogue: {error}",
                error.span().start().line
            )
        })
        .collect::<Vec<_>>();
    for row in catalogues.rows {
        let key = row.key.to_string();
        for (slot, literal) in row.values.iter().enumerate() {
            let value = literal.value();
            let location = format!(
                "{file}:{}: {key} plural slot {}",
                literal.span().start().line,
                slot + 1
            );
            for phrase in &policy.banned_fillers {
                if contains_phrase(&value, phrase) {
                    findings.push(format!("{location} contains banned filler {phrase:?}"));
                }
            }
            if let Some(cap) = policy.cap(&key) {
                let count = word_count(&value);
                if count > cap {
                    findings.push(format!("{location} has {count} words, maximum {cap}"));
                }
            }
        }
    }
    findings
}

pub(crate) fn check(root: &Path, files: &[String]) -> RuleReport {
    let catalogues = files
        .iter()
        .filter(|file| file.starts_with("crates/screens/src/strings/") && file.ends_with(".rs"))
        .collect::<Vec<_>>();
    let policy = fs::read_to_string(root.join(POLICY))
        .with_context(|| format!("read {POLICY}"))
        .and_then(|source| CopyPolicy::parse(&source));
    let mut findings = Vec::new();
    match policy {
        Ok(policy) => {
            for file in &catalogues {
                match fs::read_to_string(root.join(file)) {
                    Ok(source) => findings.extend(source_findings(file, &source, &policy)),
                    Err(error) => findings.push(format!("{file}: cannot read catalogue: {error}")),
                }
            }
        }
        Err(error) => findings.push(format!("{POLICY}: {error:#}")),
    }
    RuleReport::applied("catalogue-copy", catalogues.len(), findings)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy() -> CopyPolicy {
        CopyPolicy::parse(include_str!("../../../copy/catalogue-policy.json")).unwrap()
    }

    #[test]
    fn both_plural_slots_are_checked_with_decoded_rust_literals() {
        let source = r#"
// catalog! { plain unused_note = ("please", "you can"); }
catalog! {
    plain clean_note = ("Fine", "Fine");
    counted note_label = ("Fine", "one two three four five");
    plain bad_body = ("You\u{20}can proceed", "WE’RE SORRY");
}
"#;
        let findings = source_findings("strings.rs", source, &policy());
        assert_eq!(findings.len(), 3, "{findings:?}");
        assert!(
            findings
                .iter()
                .any(|finding| finding.contains("plural slot 2 has 5 words"))
        );
        assert!(findings.iter().any(|finding| finding.contains("you can")));
        assert!(
            findings
                .iter()
                .any(|finding| finding.contains("we're sorry"))
        );
    }

    #[test]
    fn filler_matching_uses_phrase_boundaries_and_normalizes_case_and_spacing() {
        assert!(contains_phrase("PLEASE, try again.", "please"));
        assert!(contains_phrase("YOU\n CAN continue", "you can"));
        assert!(!contains_phrase("Displeased", "please"));
        assert!(!contains_phrase("You cannot", "you can"));
        assert!(!contains_phrase("simply_named", "simply"));
    }

    #[test]
    fn placeholder_contents_count_as_one_word_and_caps_are_inclusive() {
        assert_eq!(
            word_count("Hello {full member name}, choose {count} records."),
            5
        );
        let source = r#"catalog! { plain choose_label = ("Choose {full member name} now please", "Choose {full member name} now"); }"#;
        let findings = source_findings("strings.rs", source, &policy());
        assert_eq!(findings.len(), 1);
        assert!(findings[0].contains("banned filler"));
        assert_eq!(policy().cap("some_error_label"), Some(4));
        assert_eq!(policy().cap("fetch_failed"), Some(25));
        assert_eq!(policy().cap("errorscope"), None);
    }

    #[test]
    fn malformed_rows_and_policy_fail_closed() {
        for source in [
            "catalog! { plain missing = (\"one\"); }",
            "catalog! { unknown key = (\"a\",\"b\"); }",
            "fn broken(",
        ] {
            assert!(
                !source_findings("strings.rs", source, &policy()).is_empty(),
                "{source}"
            );
        }
        assert!(CopyPolicy::parse("{}").is_err());
        let root = tempfile::tempdir().unwrap();
        assert!(!check(root.path(), &[]).findings.is_empty());
    }
}
