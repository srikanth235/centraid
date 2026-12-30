pub struct Related {
    pub id: &'static str,
    words: &'static [&'static str],
    pub covers: Covers,
}

pub enum Covers {
    Category(&'static str),
    Titles {
        said: &'static str,
        words: &'static [&'static str],
    },
}

const RELATED: &[Related] = &[
    Related {
        id: "fuel",
        words: &["petrol", "diesel", "gasoline", "fuel"],
        covers: Covers::Category("category:transport.fuel"),
    },
    Related {
        id: "groceries",
        words: &["grocery", "groceries", "supermarket", "supermarkets"],
        covers: Covers::Category("category:food.groceries"),
    },
    Related {
        id: "dining",
        words: &[
            "restaurant",
            "restaurants",
            "dining",
            "dine",
            "dined",
            "eating",
            "meal",
            "meals",
            "takeaway",
            "takeaways",
            "takeout",
        ],
        covers: Covers::Category("category:food.dining"),
    },
    Related {
        id: "transit",
        words: &[
            "cab",
            "cabs",
            "taxi",
            "taxis",
            "rideshare",
            "commute",
            "commuting",
            "transport",
            "transit",
        ],
        covers: Covers::Category("category:transport.transit"),
    },
    Related {
        id: "utilities",
        words: &["electricity", "utility", "utilities"],
        covers: Covers::Category("category:utilities.bills"),
    },
    Related {
        id: "phone",
        words: &["internet", "wifi", "broadband"],
        covers: Covers::Category("category:utilities.phone"),
    },
    Related {
        id: "clothes",
        words: &["clothes", "clothing", "shopping"],
        covers: Covers::Category("category:shopping.general"),
    },
    Related {
        id: "pay",
        words: &["salary", "wage", "wages", "paycheck", "payslip"],
        covers: Covers::Category("category:income.pay"),
    },
    Related {
        id: "pharmacy",
        words: &[
            "medicine",
            "medicines",
            "medication",
            "medications",
            "meds",
            "pharmacy",
            "pharmacies",
            "chemist",
        ],
        covers: Covers::Titles {
            said: "pharmacies",
            words: &["pharmacy", "chemist", "drugstore"],
        },
    },
    Related {
        id: "fitness",
        words: &["gym", "fitness", "membership", "crossfit", "pilates"],
        covers: Covers::Titles {
            said: "fitness",
            words: &["gym", "fit", "fitness", "crossfit", "yoga", "pilates"],
        },
    },
];

const FILLER: &[&str] = &[
    "a",
    "an",
    "bill",
    "bills",
    "cost",
    "costs",
    "expense",
    "expenses",
    "payment",
    "payments",
    "purchase",
    "purchases",
    "spend",
    "spending",
    "the",
];

#[must_use]
pub fn related_to(term: &str) -> Option<&'static Related> {
    let lower = term.to_ascii_lowercase();
    let mut words = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty() && !FILLER.contains(w));
    let first = words.next()?;
    let related = RELATED.iter().find(|r| r.words.contains(&first))?;
    words.all(|w| related.words.contains(&w)).then_some(related)
}

pub(crate) fn related(id: &str) -> Option<&'static Related> {
    RELATED.iter().find(|r| r.id == id)
}

const SEARCH_EQUIVALENTS: &[&[&str]] = &[
    &["diary", "journal"],
    &[
        "shop",
        "store",
        "supermarket",
        "grocer",
        "grocery",
        "groceries",
    ],
    &["doctor", "physician", "clinic"],
    &["dentist", "dental"],
    &["flight", "fly", "plane", "airport"],
    &["cab", "taxi", "uber", "auto", "ride", "rideshare"],
    &["gym", "workout", "fitness"],
    &["flat", "apartment", "lease", "landlord", "rent"],
    &[
        "pic", "pics", "shot", "shots", "snap", "snaps", "photo", "photos", "picture", "pictures",
    ],
    &[
        "chore",
        "chores",
        "errand",
        "errands",
        "todo",
        "task",
        "tasks",
        "reminder",
        "reminders",
    ],
    &[
        "medicine",
        "medicines",
        "medication",
        "meds",
        "pharmacy",
        "chemist",
    ],
    &["fuel", "petrol", "diesel", "gasoline"],
    &["salary", "wage", "paycheck", "payslip"],
    &["electricity", "utility", "utilities", "power"],
];

#[must_use]
pub fn search_equivalents(word: &str) -> &'static [&'static str] {
    let lower = word.to_ascii_lowercase();
    SEARCH_EQUIVALENTS
        .iter()
        .copied()
        .find(|group| group.iter().any(|w| *w == lower))
        .unwrap_or(&[])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_term_relates_only_when_every_word_does() {
        let id = |term| related_to(term).map(|r| r.id);
        assert_eq!(id("Petrol"), Some("fuel"));
        assert_eq!(id("Grocery Bill"), Some("groceries"));
        assert_eq!(id("medicines"), Some("pharmacy"));
        assert_eq!(id("Decathlon"), None);
        assert_eq!(id("Shell petrol"), None);
        assert_eq!(id("petrol Shell"), None);
        assert_eq!(id("bills"), None);
        assert_eq!(id(""), None);
    }

    #[test]
    fn every_related_category_is_one_the_vault_is_founded_with() {
        let baseline = include_str!("../../../contracts/migrations/001_baseline.sql");
        for r in RELATED {
            if let Covers::Category(slug) = r.covers {
                let key = slug.trim_start_matches("category:");
                let row = format!(
                    "X'{}', 'category', '{key}'",
                    centraid_vault::id::derive_id_bytes(slug)
                        .iter()
                        .map(|b| format!("{b:02x}"))
                        .collect::<String>()
                );
                assert!(baseline.contains(&row), "{slug}");
            }
        }
    }
}
