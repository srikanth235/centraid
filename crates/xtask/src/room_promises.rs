//! Room-level safeguards for promises that a vault kind registry cannot prove.
//!
//! The kind registry proves which data a kind trashes and versions. These checks keep the room
//! entry point visible for each app and keep unit spelling routed through the shared quantity
//! formatter. They intentionally scan the concrete app room files, not comments or tests.

use std::fs;
use std::path::Path;

use crate::rules::{RuleReport, string_literals};

const APP_ROOMS: [&str; 9] = [
    "calendar",
    "docs",
    "health",
    "locker",
    "money",
    "notes",
    "people",
    "photos",
    "reminders",
];

fn missing_room_promises(source: &str) -> Vec<&'static str> {
    let mut missing = Vec::new();
    if !source.contains("shared::trash_entry") && !source.contains("more::trash") {
        missing.push("the shared Trash entry");
    }
    if !source.contains("blocks::earlier_versions") && !source.contains("timeline::resolve") {
        missing.push("the Earlier versions entry or History");
    }
    missing
}

fn literal_has_hand_measure(literal: &str) -> bool {
    let has_unit = literal
        .split(|character: char| !character.is_alphanumeric())
        .any(|word| word.eq_ignore_ascii_case("kg") || word.eq_ignore_ascii_case("mi"));
    // A bare unit is a data key or the canonical unit word itself, not a hand-written
    // measurement. Count readable phrases and formatted values only.
    has_unit && (literal.chars().any(char::is_whitespace) || literal.contains('{'))
}

/// Every app exposes its shared Trash and version entry points, and member-facing room copy does
/// not spell the two unit abbreviations that the shared quantity formatter owns.
pub fn report(root: &Path) -> RuleReport {
    const NAME: &str = "room-promises";
    let mut findings = Vec::new();
    let mut scanned = 0;
    for app in APP_ROOMS {
        let relative = format!("crates/screens/src/room/{app}.rs");
        match fs::read_to_string(root.join(&relative)) {
            Ok(source) => {
                scanned += 1;
                for missing in missing_room_promises(&source) {
                    findings.push(format!("{relative} does not expose {missing}"));
                }
            }
            Err(error) => findings.push(format!("{relative} cannot be read: {error}")),
        }
    }
    for directory in ["crates/screens/src/room", "crates/screens/src/strings"] {
        let path = root.join(directory);
        let Ok(entries) = fs::read_dir(&path) else {
            findings.push(format!("{directory} cannot be read"));
            continue;
        };
        for entry in entries.flatten() {
            let file = entry.path();
            if file.extension().is_none_or(|extension| extension != "rs") {
                continue;
            }
            let Ok(source) = fs::read_to_string(&file) else {
                continue;
            };
            scanned += 1;
            let relative = file
                .strip_prefix(root)
                .unwrap_or(&file)
                .display()
                .to_string();
            if relative == "crates/screens/src/strings/quantity.rs" {
                continue;
            }
            for literal in string_literals(&source) {
                if literal_has_hand_measure(&literal) {
                    findings.push(format!(
                        "{relative} spells a hand-measure unit outside kit/quantity.rs: {literal:?}"
                    ));
                }
            }
        }
    }
    RuleReport::applied(NAME, scanned, findings)
}

#[cfg(test)]
mod tests {
    use super::{literal_has_hand_measure, missing_room_promises};

    #[test]
    fn a_room_without_its_trash_entry_fails_the_promise_rule() {
        let missing = missing_room_promises("blocks::earlier_versions(b, data)");
        assert_eq!(missing, ["the shared Trash entry"]);
    }

    #[test]
    fn an_app_room_with_both_data_routes_meets_the_room_promises() {
        assert!(
            missing_room_promises("shared::trash_entry(b, id); blocks::earlier_versions(b, data);")
                .is_empty()
        );
    }

    #[test]
    fn a_room_that_routes_its_history_meets_the_version_promise() {
        assert!(
            missing_room_promises("shared::trash_entry(b, id); timeline::resolve(kind, p, r, t);")
                .is_empty()
        );
    }

    #[test]
    fn hand_measure_literals_are_detected_as_words_not_substrings() {
        assert!(literal_has_hand_measure("Walked 3 mi"));
        assert!(literal_has_hand_measure("Lifted 12 KG"));
        assert!(literal_has_hand_measure("{} (mi)"));
        assert!(!literal_has_hand_measure("weight_kg"));
        assert!(!literal_has_hand_measure("kg"));
        assert!(!literal_has_hand_measure("Reminders are in the app"));
        assert!(!literal_has_hand_measure("microgram"));
    }
}
