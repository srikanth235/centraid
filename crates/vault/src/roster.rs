/// One app a card may name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RosterApp {
    /// The id a shell routes by, and a card and a thread store.
    pub id: &'static str,
}

/// The roster, in registry order. A card may name any of them and a chat may be scoped to any.
pub const APPS: [RosterApp; 9] = [
    RosterApp { id: "calendar" },
    RosterApp { id: "docs" },
    RosterApp { id: "health" },
    RosterApp { id: "locker" },
    RosterApp { id: "money" },
    RosterApp { id: "notes" },
    RosterApp { id: "people" },
    RosterApp { id: "photos" },
    RosterApp { id: "reminders" },
];

/// Every id a card may name, and a chat may be scoped to, in registry order.
pub fn ids() -> impl Iterator<Item = &'static str> {
    APPS.iter().map(|app| app.id)
}

/// Whether a card may name this app, and a chat may be scoped to it.
#[must_use]
pub fn is_app(id: &str) -> bool {
    ids().any(|known| known == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_app_is_a_card_and_a_scope() {
        assert_eq!(
            ids().collect::<Vec<_>>(),
            [
                "calendar",
                "docs",
                "health",
                "locker",
                "money",
                "notes",
                "people",
                "photos",
                "reminders"
            ]
        );
        assert!(is_app("locker") && is_app("health"));
        assert!(
            !is_app("tasks"),
            "the tasks are Reminders': there is no `tasks` app"
        );
    }
}
