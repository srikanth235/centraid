use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
pub struct LocalePack {
    pub code: String,
    pub relative_days: BTreeMap<String, i64>,
}

const RAW_PACKS: &[&str] = &[
    include_str!("../../locales/en.json"),
    include_str!("../../locales/es.json"),
    include_str!("../../locales/fr.json"),
    include_str!("../../locales/de.json"),
    include_str!("../../locales/hi.json"),
];

pub fn all_packs() -> &'static [LocalePack] {
    static PACKS: OnceLock<Vec<LocalePack>> = OnceLock::new();
    PACKS.get_or_init(|| {
        RAW_PACKS
            .iter()
            .map(|raw| serde_json::from_str::<LocalePack>(raw).expect("valid embedded locale pack"))
            .collect()
    })
}

pub fn relative_day_entries() -> &'static [(String, i64)] {
    static ENTRIES: OnceLock<Vec<(String, i64)>> = OnceLock::new();
    ENTRIES.get_or_init(|| {
        let mut pairs: Vec<(String, i64)> = Vec::new();
        for pack in all_packs() {
            if pack.code == "en" {
                continue;
            }
            for (word, offset) in &pack.relative_days {
                pairs.push((word.to_lowercase(), *offset));
            }
        }
        // Longest phrase first so multi-word entries ("pasado mañana", "बीता कल") win over single words.
        pairs.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.0.cmp(&b.0)));
        pairs
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_five_v0_locale_packs_load() {
        let codes: Vec<&str> = all_packs().iter().map(|p| p.code.as_str()).collect();
        assert_eq!(codes, vec!["en", "es", "fr", "de", "hi"]);
    }
}
