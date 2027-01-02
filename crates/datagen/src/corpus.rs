use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde::Deserialize;

use crate::rng::SeededRng;
use crate::synth::Split;

const SUPPLEMENT: &str = "everyday.jsonl";

const CORPUS_SOURCES: &[(&str, &str)] = &[
    ("money.jsonl", include_str!("../corpus/money.jsonl")),
    ("cal_tasks.jsonl", include_str!("../corpus/cal_tasks.jsonl")),
    (
        "people_places.jsonl",
        include_str!("../corpus/people_places.jsonl"),
    ),
    (
        "notes_docs_photos.jsonl",
        include_str!("../corpus/notes_docs_photos.jsonl"),
    ),
    (
        "health_calc_multi.jsonl",
        include_str!("../corpus/health_calc_multi.jsonl"),
    ),
    (
        "dialogue_safety.jsonl",
        include_str!("../corpus/dialogue_safety.jsonl"),
    ),
    (
        "hard_contrasts.jsonl",
        include_str!("../corpus/hard_contrasts.jsonl"),
    ),
    ("clarify.jsonl", include_str!("../corpus/clarify.jsonl")),
    (
        "multiturn_corrections.jsonl",
        include_str!("../corpus/multiturn_corrections.jsonl"),
    ),
    (
        "completeness.jsonl",
        include_str!("../corpus/completeness.jsonl"),
    ),
    (
        "actions_pr1316.jsonl",
        include_str!("../corpus/actions_pr1316.jsonl"),
    ),
    (SUPPLEMENT, include_str!("../corpus/everyday.jsonl")),
];

#[derive(Debug, Clone, Deserialize)]
pub struct CorpusEntry {
    pub family: String,
    pub group: String,
    pub register: String,
    pub text: String,
}

#[derive(Debug)]
pub struct CorpusBank {
    by_family_group: BTreeMap<(String, String), Vec<CorpusEntry>>,
    families: Vec<String>,
    total: usize,
}

impl CorpusBank {
    fn load() -> Result<Self, String> {
        let mut by_family_group: BTreeMap<(String, String), Vec<CorpusEntry>> = BTreeMap::new();
        let mut total = 0usize;
        for (name, raw) in CORPUS_SOURCES {
            for (idx, line) in raw.lines().enumerate() {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let entry: CorpusEntry = serde_json::from_str(trimmed)
                    .map_err(|e| format!("{name}:{}: {e}", idx + 1))?;
                if *name == SUPPLEMENT && entry.group != "A" {
                    return Err(format!("{name}:{}: training additions only", idx + 1));
                }
                if !matches!(entry.group.as_str(), "A" | "B1" | "B2") {
                    return Err(format!(
                        "{name}:{}: invalid group {:?}",
                        idx + 1,
                        entry.group
                    ));
                }
                by_family_group
                    .entry((entry.family.clone(), entry.group.clone()))
                    .or_default()
                    .push(entry);
                total += 1;
            }
        }
        let mut fam_set = std::collections::BTreeSet::new();
        for (fam, _) in by_family_group.keys() {
            fam_set.insert(fam.clone());
        }
        Ok(Self {
            by_family_group,
            families: fam_set.into_iter().collect(),
            total,
        })
    }

    #[must_use]
    pub fn group_for(split: Split) -> &'static str {
        match split {
            Split::Train => "A",
            Split::Val => "B1",
            Split::Test => "B2",
        }
    }

    #[must_use]
    pub fn get(&self, family: &str, split: Split) -> &[CorpusEntry] {
        self.by_family_group
            .get(&(family.to_owned(), Self::group_for(split).to_owned()))
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    #[must_use]
    pub fn get_group(&self, family: &str, group: &str) -> &[CorpusEntry] {
        self.by_family_group
            .get(&(family.to_owned(), group.to_owned()))
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    #[must_use]
    pub fn pick<'a>(&'a self, family: &str, split: Split, rng: &mut SeededRng) -> &'a str {
        let entries = self.get(family, split);
        assert!(
            !entries.is_empty(),
            "empty corpus family {family} for {split:?}"
        );
        entries[rng.gen_range(entries.len())].text.as_str()
    }

    #[must_use]
    pub fn pick_matching<'a>(
        &'a self,
        family: &str,
        split: Split,
        rng: &mut SeededRng,
        pred: impl Fn(&str) -> bool,
    ) -> Option<&'a str> {
        let entries = self.get(family, split);
        let hits: Vec<&'a str> = entries
            .iter()
            .map(|e| e.text.as_str())
            .filter(|t| pred(t))
            .collect();
        if hits.is_empty() {
            None
        } else {
            Some(hits[rng.gen_range(hits.len())])
        }
    }

    #[must_use]
    pub fn families(&self) -> &[String] {
        &self.families
    }

    #[must_use]
    pub fn total(&self) -> usize {
        self.total
    }
}

#[must_use]
pub fn bank() -> &'static CorpusBank {
    static BANK: OnceLock<CorpusBank> = OnceLock::new();
    BANK.get_or_init(|| CorpusBank::load().expect("valid committed corpus jsonl"))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::synth::{canonical_prompt_stem, normalize};

    #[test]
    fn corpus_keeps_every_shared_family_and_has_zero_cross_group_collisions() {
        let b = bank();
        let training_only = [
            "read_person_met",
            "read_album_named",
            "read_rule_merchant",
            "read_txn_since_weekday",
            "read_month_transfers",
            "read_spend_without_transfers",
            "read_category_month",
            "read_income_account",
            "multi_pair_star_task",
            "mt_txn_account",
            "mt_txn_category",
            "reading_weight_at",
            "multi_txn_task_star",
            "multi_event_task_note",
            "cf_trash_target",
            "cf_txn_complete",
            "cf_txn_missing_amount",
            "cf_unsupported_money",
            "cf_mt_plural_trash",
            "cf_pending_missing_val",
            "cf_read_missing_ref",
            "read_vault_topic_train",
        ];
        assert_eq!(b.total(), 16_479 + 408 + 80);
        assert_eq!(b.families().len(), 372 + training_only.len());
        let expected_registers = BTreeSet::from([
            "terse",
            "plain",
            "conversational",
            "indirect",
            "implicit",
            "regional",
        ]);
        for family in training_only {
            let entries = b.get(family, Split::Train);
            assert!(entries.len() >= 20, "{family}: {}", entries.len());
            let registers = entries
                .iter()
                .map(|e| e.register.as_str())
                .collect::<BTreeSet<_>>();
            assert_eq!(registers, expected_registers, "{family}");
        }

        let mut exact_by_group: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
        let mut norm_by_group: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
        let mut stem_by_group: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();

        for fam in b.families() {
            for grp in ["A", "B1", "B2"] {
                let entries = b.get_group(fam, grp);
                if training_only.contains(&fam.as_str()) && grp != "A" {
                    assert!(entries.is_empty(), "unexpected extension of frozen split");
                    continue;
                }
                assert!(!entries.is_empty(), "missing {fam}/{grp}");
                let exacts = exact_by_group.entry(grp).or_default();
                let norms = norm_by_group.entry(grp).or_default();
                let stems = stem_by_group.entry(grp).or_default();
                for e in entries {
                    exacts.insert(e.text.clone());
                    let n = normalize(&e.text);
                    let s = canonical_prompt_stem(&n);
                    norms.insert(n);
                    if !s.is_empty() {
                        stems.insert(s);
                    }
                }
            }
        }

        for (ga, gb) in [("A", "B1"), ("A", "B2"), ("B1", "B2")] {
            assert!(
                exact_by_group[ga].is_disjoint(&exact_by_group[gb]),
                "exact collisions {ga}/{gb}"
            );
            assert!(
                norm_by_group[ga].is_disjoint(&norm_by_group[gb]),
                "normalized collisions {ga}/{gb}"
            );
            assert!(
                stem_by_group[ga].is_disjoint(&stem_by_group[gb]),
                "stem collisions {ga}/{gb}"
            );
        }
    }
}
