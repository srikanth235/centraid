use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CheckError {
    NeedsTime,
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
    Validation {
        fallback: String,
    },
}

impl CheckError {
    #[must_use]
    pub fn member_message(&self) -> String {
        match self {
            Self::NeedsTime => {
                "That needs a specific time (for example, 6 pm). What time should I use?".to_owned()
            }
            Self::WholeNoteReplace => {
                "To rewrite a whole note, open it in Notes. From chat I can add, check off, or remove items."
                    .to_owned()
            }
            Self::DuplicateItem { item } => format!("\"{item}\" is already on that list."),
            Self::MissingItem { item } => format!("\"{item}\" isn't on that list."),
            Self::ImpossibleWindow { detail } => {
                format!("That date range doesn't overlap ({detail}). Try a single day or a valid range.")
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
            Self::Validation { fallback } => fallback.clone(),
        }
    }
}

#[must_use]
pub fn classify_savepoint_error(raw: &str) -> CheckError {
    let trimmed = raw.trim();
    if trimmed.contains("YYYY-MM-DD") || trimmed.contains("wall clock") {
        return CheckError::NeedsTime;
    }
    if trimmed.contains("open it in Notes") {
        return CheckError::WholeNoteReplace;
    }
    if let Some(rest) = trimmed.strip_prefix('"')
        && let Some(item) = rest.strip_suffix("\" is already on that list.")
    {
        return CheckError::DuplicateItem {
            item: item.to_owned(),
        };
    }
    if let Some(rest) = trimmed.strip_prefix('"')
        && let Some(item) = rest.strip_suffix("\" isn't on that list.")
    {
        return CheckError::MissingItem {
            item: item.to_owned(),
        };
    }
    if trimmed.contains('`') || trimmed.contains("JSON") || trimmed.contains("schema") {
        return CheckError::Validation {
            fallback: "I couldn't prepare that change with the details given. Could you rephrase?"
                .to_owned(),
        };
    }
    CheckError::Validation {
        fallback: trimmed.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn never_leaks_iso_wall_clock_validator_text() {
        let err = classify_savepoint_error(
            "`starts` is 2026-12-18; with this timing it is a wall clock to the minute, YYYY-MM-DDTHH:MM.",
        );
        assert_eq!(err, CheckError::NeedsTime);
        let msg = err.member_message();
        assert!(!msg.contains("YYYY-MM-DD"));
        assert!(!msg.contains("`"));
    }

    #[test]
    fn classifies_duplicate_and_whole_note_replace() {
        assert_eq!(
            classify_savepoint_error("\"Sunscreen\" is already on that list."),
            CheckError::DuplicateItem {
                item: "Sunscreen".to_owned()
            }
        );
        assert_eq!(
            classify_savepoint_error("To rewrite a whole note, open it in Notes."),
            CheckError::WholeNoteReplace
        );
    }
}
