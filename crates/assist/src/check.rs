use std::fmt;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CheckError {
    NeedsTime,
    NeedsDate {
        field: String,
    },
    TypeMismatch {
        field: String,
        kind: String,
    },
    WholeNoteReplace,
    DuplicateItem {
        item: String,
    },
    MissingItem {
        item: String,
    },
    ImpossibleWindow {
        detail: String,
    },
    AmbiguousTarget {
        count: usize,
    },
    LowMargin {
        assumed: String,
        alternative: String,
    },
    OutOfScope,
    MathError {
        detail: String,
    },
    Other(String),
}

fn human_field(field: &str) -> String {
    match field {
        "expires_on" => "expiry date".to_owned(),
        "starts" => "start time".to_owned(),
        "ends" => "end time".to_owned(),
        "due" => "due date".to_owned(),
        "moving_s" => "duration".to_owned(),
        "distance_m" => "distance".to_owned(),
        "amount_minor" => "amount".to_owned(),
        "id" => "item".to_owned(),
        other => other.replace('_', " "),
    }
}

fn human_kind(kind: &str) -> String {
    match kind {
        "task" => "reminder".to_owned(),
        other => other.replace('_', " "),
    }
}

impl fmt::Display for CheckError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.member_message())
    }
}

impl std::error::Error for CheckError {}

impl CheckError {
    #[must_use]
    pub fn member_message(&self) -> String {
        match self {
            Self::NeedsTime => {
                "That needs a specific time (for example, 6 pm). What time should I use?".to_owned()
            }
            Self::NeedsDate { field } => format!(
                "That {} needs a calendar date (for example, 19 Dec). Which date should I use?",
                human_field(field)
            ),
            Self::TypeMismatch { field, kind } => format!(
                "That {} doesn't fit a {}.",
                human_field(field),
                human_kind(kind)
            ),
            Self::WholeNoteReplace => {
                "To rewrite a whole note, open it in Notes. From chat I can add, check off, or remove items."
                    .to_owned()
            }
            Self::DuplicateItem { item } => format!("\"{item}\" is already on that list."),
            Self::MissingItem { item } => format!("\"{item}\" isn't on that list."),
            Self::ImpossibleWindow { .. } => {
                "Those dates contradict each other, so nothing could match. Which day or range did you mean?"
                    .to_owned()
            }
            Self::AmbiguousTarget { count } => {
                format!("Found {count} matches. Which one did you mean?")
            }
            Self::LowMargin {
                assumed,
                alternative,
            } => format!("Showing {assumed}. Did you mean {alternative}?"),
            Self::OutOfScope => {
                "I can't do that from chat. Try asking about something in your vault.".to_owned()
            }
            Self::MathError { detail } => detail.clone(),
            Self::Other(detail) => {
                let trimmed = detail.trim();
                let lower = trimmed.to_ascii_lowercase();
                if trimmed.contains('`')
                    || trimmed.starts_with('/')
                    || lower.contains("json")
                    || lower.contains("schema")
                    || lower.contains("is not of type")
                    || lower.contains("required property")
                    || lower.contains("additional properties")
                    || trimmed.contains("FREQ")
                    || lower.contains("recurrence rule")
                {
                    "I couldn't prepare that change with the details given. Could you rephrase?"
                        .to_owned()
                } else {
                    trimmed.to_owned()
                }
            }
        }
    }
}

use crate::exec::{QueryCall, SlotValue};

fn filter_str<'a>(query: &'a QueryCall, key: &str) -> Option<&'a str> {
    match query.filters.get(key) {
        Some(SlotValue::Text(s) | SlotValue::Enum(s)) => Some(s.as_str()),
        _ => None,
    }
}

fn day_bounds(value: &str) -> Option<(String, String)> {
    let day = |s: &str| {
        if s.len() >= 16 && s.as_bytes()[10] == b'T' {
            let p = &s[..10];
            (p.as_bytes()[4] == b'-' && p.as_bytes()[7] == b'-').then(|| p.to_owned())
        } else {
            (s.len() == 10 && s.as_bytes()[4] == b'-' && s.as_bytes()[7] == b'-')
                .then(|| s.to_owned())
        }
    };
    if let Some((lo, hi)) = value.split_once("..") {
        return Some((day(lo)?, day(hi)?));
    }
    if value.len() >= 16 && value.as_bytes()[10] == b'T' {
        let d = day(value)?;
        return Some((d.clone(), d));
    }
    if value.len() == 7 && value.as_bytes()[4] == b'-' {
        return Some((format!("{value}-01"), format!("{value}-31")));
    }
    day(value).map(|d| (d.clone(), d))
}

pub fn check_query_coherence(query: &QueryCall) -> Result<(), CheckError> {
    for stem in ["day", "start", "due", "posted", "taken", "occurred"] {
        let bounds = |key: &str| filter_str(query, key).and_then(day_bounds);
        let eq = bounds(stem);
        let after = bounds(&format!("{stem}_after"));
        let before = bounds(&format!("{stem}_before"));
        let through = bounds(&format!("{stem}_through"));
        let impossible = matches!((&eq, &after), (Some(e), Some(a)) if e.1 <= a.1)
            || matches!((&eq, &before), (Some(e), Some(b)) if e.0 >= b.0)
            || matches!((&after, &before), (Some(a), Some(b)) if b.0 <= a.1)
            || matches!((&after, &through), (Some(a), Some(t)) if t.1 <= a.1);
        if impossible {
            return Err(CheckError::ImpossibleWindow {
                detail: stem.to_owned(),
            });
        }
    }
    Ok(())
}

pub fn check_query_against_catalog(
    query: &QueryCall,
    catalog: &crate::manifest::CatalogManifest,
) -> Result<(), CheckError> {
    if matches!(query.kind.as_str(), "page" | "aggregate") {
        return Ok(());
    }
    let Some(read_card) = catalog.read(&query.kind) else {
        return Ok(());
    };
    for (name, val) in &query.filters {
        if matches!(
            name.as_str(),
            "sort" | "limit" | "field" | "id" | "within" | "exclude"
        ) {
            continue;
        }
        let field_def = read_card
            .fields
            .iter()
            .find(|f| f.name == *name)
            .or_else(|| {
                if matches!(name.as_str(), "title" | "text") {
                    return read_card.fields.iter().find(|f| f.name == "query");
                }
                let base = name
                    .strip_suffix("_before")
                    .or_else(|| name.strip_suffix("_after"))
                    .or_else(|| name.strip_suffix("_through"))?;
                read_card.fields.iter().find(|f| {
                    f.name == base && matches!(f.field_type, crate::manifest::FieldType::Date)
                })
            });
        let Some(field) = field_def else {
            return Err(CheckError::Other(format!(
                "I can't filter {} by {}.",
                human_kind(&query.kind),
                human_field(name)
            )));
        };
        if let crate::manifest::FieldType::Enum(variants) = &field.field_type
            && !variants.is_empty()
            && let SlotValue::Text(s) | SlotValue::Enum(s) = val
            && !variants.iter().any(|v| v == s)
        {
            return Err(CheckError::Other(format!(
                "I don't recognize \"{s}\" for {}. Try one of: {}.",
                human_field(name),
                variants.join(", ")
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    #[test]
    fn typed_errors_format_cleanly_and_never_mask_dates_as_times() {
        let need_time = CheckError::NeedsTime.member_message();
        assert!(!need_time.contains("YYYY-MM-DD"));
        assert!(!need_time.contains('`'));

        let need_date = CheckError::NeedsDate {
            field: "expires_on".to_owned(),
        }
        .member_message();
        assert!(need_date.contains("expiry date"));
        assert!(!need_date.contains("expires_on"));
        assert!(!need_date.contains("specific time"));

        let unmasked = CheckError::Other("an expiry date must be YYYY-MM-DD".to_owned());
        assert_eq!(
            unmasked.member_message(),
            "an expiry date must be YYYY-MM-DD"
        );

        assert_eq!(
            CheckError::DuplicateItem {
                item: "Sunscreen".to_owned(),
            }
            .member_message(),
            "\"Sunscreen\" is already on that list."
        );
        assert!(
            CheckError::WholeNoteReplace
                .member_message()
                .contains("open it in Notes")
        );
    }

    #[test]
    fn rejects_contradictory_date_windows() {
        let q = QueryCall {
            kind: "daily_figure".to_owned(),
            within: None,
            exclude: Vec::new(),
            filters: BTreeMap::from([
                ("day".to_owned(), SlotValue::Text("2026-12-15".to_owned())),
                (
                    "day_after".to_owned(),
                    SlotValue::Text("2026-12-16".to_owned()),
                ),
            ]),
            aggregate: None,
            page: None,
        };
        let err = check_query_coherence(&q).unwrap_err();
        assert!(matches!(err, CheckError::ImpossibleWindow { .. }));
        let msg = err.member_message();
        assert!(!msg.contains("2026-"), "must not leak ISO dates: {msg}");

        let range_conflict = QueryCall {
            kind: "daily_figure".to_owned(),
            within: None,
            exclude: Vec::new(),
            filters: BTreeMap::from([
                (
                    "day".to_owned(),
                    SlotValue::Text("2026-12-07..2026-12-13".to_owned()),
                ),
                (
                    "day_after".to_owned(),
                    SlotValue::Text("2026-12-07..2026-12-13".to_owned()),
                ),
            ]),
            aggregate: None,
            page: None,
        };
        assert!(matches!(
            check_query_coherence(&range_conflict),
            Err(CheckError::ImpossibleWindow { .. })
        ));
    }
}
