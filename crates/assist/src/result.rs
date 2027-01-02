//! Result cards, quick-tap chips, and guide deep-links returned by a turn.

use crate::state::WorkingSet;

pub const CARD_CAP: usize = 6;

/// A reference to one real row, with just enough words to name it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    pub app: String,
    pub entity: String,
    pub id: String,
    pub qualifier: String,
    pub title: String,
    pub subtitle: String,
    pub meta: String,
    pub said: String,
}

impl Card {
    #[must_use]
    pub fn new(
        app: impl Into<String>,
        entity: impl Into<String>,
        id: impl Into<String>,
        title: impl Into<String>,
    ) -> Self {
        Self {
            app: app.into(),
            entity: entity.into(),
            id: id.into(),
            qualifier: String::new(),
            title: title.into(),
            subtitle: String::new(),
            meta: String::new(),
            said: String::new(),
        }
    }

    #[must_use]
    pub fn subtitle(mut self, subtitle: impl Into<String>) -> Self {
        self.subtitle = subtitle.into();
        self
    }

    #[must_use]
    pub fn meta(mut self, meta: impl Into<String>) -> Self {
        self.meta = meta.into();
        self
    }

    #[must_use]
    pub fn qualifier(mut self, qualifier: impl Into<String>) -> Self {
        self.qualifier = qualifier.into();
        self
    }

    #[must_use]
    pub fn said(mut self, said: impl Into<String>) -> Self {
        self.said = said.into();
        self
    }
}

/// Kind of quick-tap chip rendered beside an answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChipKind {
    ResolveSlot,
    OpenRoute,
}

/// One 0-ms quick-tap chip (`Proposal` slot fill or route jump).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chip {
    pub id: String,
    pub label: String,
    pub kind: ChipKind,
    pub payload: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ran {
    Told,
    Talked {
        attached: bool,
    },
    Read {
        set: Box<WorkingSet>,
        reduced: Option<Reduced>,
        /// The name the member used, when it fits two or more items.
        shared_name: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reduced {
    pub op: String,
    pub field: String,
}

/// Deep-link guide card (e.g. `open("locker.wall")`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Guide {
    pub id: String,
    pub title: String,
    pub route: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_is_a_reference_with_words_to_name_it() {
        let card = Card::new("reminders", "task", "t1", "Pick up the dry cleaning")
            .subtitle("2026-10-01")
            .meta("overdue")
            .qualifier("2026-10-08");
        assert_eq!(card.app, "reminders");
        assert_eq!(card.entity, "task");
        assert_eq!(card.id, "t1");
        assert_eq!(card.title, "Pick up the dry cleaning");
        assert_eq!(card.subtitle, "2026-10-01");
        assert_eq!(card.meta, "overdue");
        assert_eq!(card.qualifier, "2026-10-08");
    }
}
