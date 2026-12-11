use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct Day1Bank {
    pub task_add: Vec<String>,
    pub task_add_nodate: Vec<String>,
    pub task_finished_read: Vec<String>,
    pub event_booked_read: Vec<String>,
    pub note_append: Vec<String>,
    pub note_code: Vec<String>,
    pub note_exists_read: Vec<String>,
    pub note_edited_read: Vec<String>,
    pub overdue_tagged_read: Vec<String>,
    pub overdue_tagged_edit: Vec<String>,
    pub account_bare_read: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct ParaphraseBank {
    pub actions: BTreeMap<String, Vec<String>>,
    pub reads: BTreeMap<String, Vec<String>>,
    pub guides: BTreeMap<String, Vec<String>>,
    pub day1: Day1Bank,
}

#[must_use]
pub fn bank() -> &'static ParaphraseBank {
    static BANK: OnceLock<ParaphraseBank> = OnceLock::new();
    BANK.get_or_init(|| {
        serde_json::from_str(include_str!("../assets/paraphrases.json"))
            .expect("valid paraphrases.json bank")
    })
}

#[must_use]
pub fn pick_str(items: &[String], idx: usize) -> &str {
    items[idx % items.len()].as_str()
}

#[must_use]
pub fn fill_placeholders(template: &str, vars: &[(&str, &str)]) -> String {
    let mut out = template.to_owned();
    for (k, v) in vars {
        out = out.replace(&format!("{{{k}}}"), v);
    }
    out
}

#[cfg(test)]
mod tests {
    use centraid_assist::manifest::compiled_manifest;

    use super::*;

    #[test]
    fn every_action_read_and_guide_in_compiled_manifest_has_paraphrases() {
        let catalog = compiled_manifest();
        let b = bank();

        assert_eq!(catalog.actions.len(), 85);
        assert_eq!(catalog.reads.len(), 17);
        assert_eq!(catalog.guides.len(), 8);

        for action in &catalog.actions {
            let phrases = b
                .actions
                .get(&action.op)
                .unwrap_or_else(|| panic!("missing paraphrase entry for action {}", action.op));
            assert!(
                !phrases.is_empty(),
                "empty paraphrase list for {}",
                action.op
            );
        }
        for read in &catalog.reads {
            let phrases = b
                .reads
                .get(&read.kind)
                .unwrap_or_else(|| panic!("missing paraphrase entry for read {}", read.kind));
            assert!(
                !phrases.is_empty(),
                "empty paraphrase list for {}",
                read.kind
            );
        }
        for guide in &catalog.guides {
            let phrases = b
                .guides
                .get(&guide.id)
                .unwrap_or_else(|| panic!("missing paraphrase entry for guide {}", guide.id));
            assert!(
                !phrases.is_empty(),
                "empty paraphrase list for {}",
                guide.id
            );
        }

        let forbidden = [
            "[",
            "):",
            "#0",
            "#1",
            "opening minor",
            "amount minor",
            "external ref",
            "posted on",
            "arrived label",
        ];
        for list in b
            .actions
            .values()
            .chain(b.reads.values())
            .chain(b.guides.values())
        {
            for p in list {
                let low = p.to_ascii_lowercase();
                for bad in forbidden {
                    assert!(!low.contains(bad), "forbidden shortcut {bad:?} in {p:?}");
                }
            }
        }
    }
}
