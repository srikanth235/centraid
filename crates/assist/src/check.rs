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
        "id" => "item".to_owned(),
        other => other.replace('_', " "),
    }
}

fn human_kind(kind: &str) -> String {
    match kind {
        "task" => "reminder".to_owned(),
        other => centraid_domain::chat::KINDS
            .iter()
            .find(|view| view.id == other)
            .map_or_else(|| other.replace('_', " "), |view| view.name.to_owned()),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_errors_format_cleanly_and_never_mask_dates_as_times() {
        assert_eq!(human_kind("txn"), "transaction");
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
}
