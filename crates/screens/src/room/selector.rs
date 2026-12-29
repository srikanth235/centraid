//! Room selector registry. Each interactive element has one event address, and duplicate claims are refused.

use std::collections::{BTreeMap, BTreeSet};

use centraid_api_proto::core_v1::RoomMenuItem;
use centraid_domain::action::{MAX_TARGETS, Target};
use centraid_domain::catalogue::ACTIONS;

/// What a room refuses to be finished as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoomError {
    /// Two elements claimed one selector.
    Repeated(String),
    /// A handler named an action the catalogue does not hold.
    UnknownAction(String),
    /// A set action took no ids or more than the catalogue allows.
    TargetSet(String),
    /// A selector was claimed with no text.
    Empty,
}

impl std::fmt::Display for RoomError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Repeated(id) => write!(f, "selector `{id}` is claimed twice in one room"),
            Self::UnknownAction(name) => write!(f, "`{name}` is not in the action catalogue"),
            Self::TargetSet(name) => write!(f, "`{name}` takes between 1 and {MAX_TARGETS} ids"),
            Self::Empty => f.write_str("a selector must not be empty"),
        }
    }
}

impl std::error::Error for RoomError {}

/// A catalogue action with the input a tap sends it.
#[derive(Debug, Clone, PartialEq)]
pub struct Act {
    pub name: String,
    pub input: serde_json::Value,
    /// An editor's autosave: the vault folds it into the edit session's one version.
    pub quiet: bool,
    /// Once it commits, the page returns to its parent (a detail whose record just left).
    pub back: bool,
    /// Once it commits, the page is replaced by this room (the chat that just left, for a new one).
    pub replace: Option<String>,
}

impl Act {
    /// The action `name` (`kind.verb` or `kind.verb/qualifier`) over `input`.
    #[must_use]
    pub fn new(name: &str, input: serde_json::Value) -> Self {
        Self {
            name: name.to_owned(),
            input,
            quiet: false,
            back: false,
            replace: None,
        }
    }

    /// Run as an editor's autosave.
    #[must_use]
    pub fn quiet(mut self) -> Self {
        self.quiet = true;
        self
    }

    /// Replace the page with the room `key` once committed.
    #[must_use]
    pub fn then_replace(mut self, key: &str) -> Self {
        self.replace = Some(key.to_owned());
        self
    }

    /// Return to the parent page once committed.
    #[must_use]
    pub fn then_back(mut self) -> Self {
        self.back = true;
        self
    }

    fn check(&self) -> Result<(), RoomError> {
        let Some(decl) = ACTIONS.iter().find(|each| each.name() == self.name) else {
            return Err(RoomError::UnknownAction(self.name.clone()));
        };
        if decl.target == Target::Set {
            let count = self
                .input
                .get("ids")
                .and_then(serde_json::Value::as_array)
                .map_or(0, Vec::len);
            if count == 0 || count > MAX_TARGETS {
                return Err(RoomError::TargetSet(self.name.clone()));
            }
        }
        Ok(())
    }
}

/// What a selector does when it is tapped, or its field changes.
#[derive(Debug, Clone, PartialEq)]
pub enum Handler {
    /// Run a catalogue action.
    Act(Act),
    /// Push the room named `key`.
    Open(String),
    OpenSearchResult(String),
    SearchApp(String),
    RecentSearch(String),
    /// Open a new chat with this question retained as its draft context.
    Ask(String),
    /// Pop to the parent.
    Back,
    /// The room's own business: the screen is told the tag.
    Tag(String),
    /// Toggle one target in the selection.
    Pick(String),
    /// Turn Select mode on or off.
    SelectMode(bool),
    /// Select mode on, with this row already picked (a row menu's "Select").
    SelectWith(String),
    SelectPhotos {
        start: bool,
    },
    /// Select every target the room lists.
    SelectAll,
    /// Open the search field.
    SearchOpen,
    /// Close the search field and clear its term (✕).
    SearchClose,
    /// The search field's text.
    SearchTerm,
    /// Toggle one filter item.
    Filter(String),
    /// Clear every filter item.
    FilterClear,
    /// Clear every filter item, then tell the screen the tag.
    ClearKept(String),
    /// Choose the root lens (view, zoom, list).
    Lens(String),
    /// A text field: its edits land in the field state under this name.
    Field(String),
    /// Answer the status line's Undo.
    Undo,
    /// Take up what the status line offers (`screen::Offer`).
    Offer,
    /// The next page of the section or canvas that carries this selector.
    NextPage(String),
}

/// The selectors of one room and what each does.
#[derive(Debug, Default, Clone)]
pub struct Sel {
    used: BTreeSet<String>,
    handlers: BTreeMap<String, Handler>,
    errors: Vec<RoomError>,
    rows: Vec<String>,
    pub(super) page_turns: BTreeMap<String, u32>,
    alerting: BTreeSet<String>,
}

impl Sel {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether the item has an alert, as [`super::screen::Build::know_alerts`] found it.
    pub(super) fn has_alert(&self, id: &str) -> bool {
        self.alerting.contains(id)
    }

    /// Claim `id` for `handler` and return the id.
    pub fn on(&mut self, id: impl Into<String>, handler: Handler) -> String {
        let id = self.claim(id);
        if let Handler::Act(act) = &handler
            && let Err(error) = act.check()
        {
            self.errors.push(error);
        }
        if let Handler::Open(route) | Handler::OpenSearchResult(route) = &handler
            && let Some(entity_id) = super::ui::detail_entity_id(route)
        {
            self.rows.push(entity_id.to_owned());
        }
        self.handlers.insert(id.clone(), handler);
        id
    }

    pub(super) fn set_alerting(&mut self, ids: impl IntoIterator<Item = String>) {
        self.alerting.extend(ids);
    }

    pub(super) fn retire_menu_items(&mut self, items: &[RoomMenuItem]) {
        for item in items {
            self.handlers.remove(&item.selector_id);
            self.retire_menu_items(&item.submenu);
        }
    }

    /// Claim the selector of `section`'s next page. Every page has its own, so a tap that arrives
    /// twice asks once.
    pub fn next_page(&mut self, id: &str, section: &str) -> String {
        let id = match self.page_turns.get(section) {
            Some(turn) => format!("{id}/{turn}"),
            None => id.to_owned(),
        };
        self.on(id, Handler::NextPage(section.to_owned()))
    }

    /// Claim `id` for `handler`, or hand an id already claimed to it.
    pub fn rebind(&mut self, id: &str, handler: Handler) -> String {
        if !self.used.contains(id) {
            return self.on(id, handler);
        }
        self.handlers.insert(id.to_owned(), handler);
        id.to_owned()
    }

    /// Keep only handlers that cannot write data while a build is showing its read-failure state,
    /// and the More sheet's own rows, which no read fills.
    pub fn fail_closed(&mut self, more: &BTreeSet<String>) {
        self.rows.clear();
        self.handlers.retain(|id, handler| {
            more.contains(id)
                || matches!(
                handler,
                Handler::Back
                    | Handler::SearchOpen
                    | Handler::SearchTerm
                    | Handler::SearchClose
                    | Handler::Filter(_)
                    | Handler::FilterClear
                    | Handler::Lens(_)
            ) || matches!(handler, Handler::Tag(tag) if tag.starts_with("tab:") || tag.starts_with("nav:"))
                || matches!(handler, Handler::Open(route) if route == super::shell::SETTINGS || route == super::setup::COURTYARD)
        });
    }

    /// What a tap on `id` picks, while the room is selecting.
    #[must_use]
    pub fn picks(&self, id: &str) -> Option<&str> {
        match self.handlers.get(id) {
            Some(Handler::Pick(target)) => Some(target),
            _ => None,
        }
    }

    #[must_use]
    pub fn handles(&self, id: &str) -> bool {
        self.handlers.contains_key(id)
    }

    /// Claim `id` for something that is addressed but does nothing on its own (a scroll anchor, a
    /// row whose tap is its mark's).
    pub fn anchor(&mut self, id: impl Into<String>) -> String {
        self.claim(id)
    }

    fn claim(&mut self, id: impl Into<String>) -> String {
        let id = id.into();
        if id.is_empty() {
            self.errors.push(RoomError::Empty);
        } else if !self.used.insert(id.clone()) {
            self.errors.push(RoomError::Repeated(id.clone()));
        }
        id
    }

    /// Whether `id` was claimed.
    #[must_use]
    pub fn has(&self, id: &str) -> bool {
        self.used.contains(id)
    }

    /// Every selector claimed, in name order.
    pub fn ids(&self) -> impl Iterator<Item = &str> {
        self.used.iter().map(String::as_str)
    }

    /// The refusals so far.
    #[must_use]
    pub fn errors(&self) -> &[RoomError] {
        &self.errors
    }

    /// The map, or the first refusal.
    ///
    /// # Errors
    /// A repeated or empty selector, an unknown action, a set action with no ids.
    pub fn finish(self) -> Result<HandlerMap, RoomError> {
        match self.errors.into_iter().next() {
            Some(error) => Err(error),
            None => Ok(HandlerMap {
                handlers: self.handlers,
                anchors: self.used,
                rows: self.rows,
            }),
        }
    }
}

/// The finished map of a room.
#[derive(Debug, Default, Clone)]
pub struct HandlerMap {
    handlers: BTreeMap<String, Handler>,
    anchors: BTreeSet<String>,
    pub(super) rows: Vec<String>,
}

impl HandlerMap {
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&Handler> {
        self.handlers.get(id)
    }

    pub(super) fn way_out(&mut self) -> String {
        let id = "system/back".to_owned();
        self.handlers.insert(id.clone(), Handler::Back);
        id
    }

    /// Whether the room holds this selector at all (handler or not).
    #[must_use]
    pub fn knows(&self, id: &str) -> bool {
        self.anchors.contains(id)
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.anchors.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.anchors.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_repeated_selector_is_refused_when_the_room_is_finished() {
        let mut sel = Sel::new();
        sel.on("row/1", Handler::Open("note/1".into()));
        sel.on("row/1", Handler::Back);
        assert_eq!(
            sel.finish().unwrap_err(),
            RoomError::Repeated("row/1".into())
        );
    }

    #[test]
    fn an_anchor_and_a_handler_cannot_share_a_selector() {
        let mut sel = Sel::new();
        sel.anchor("row/1");
        sel.on("row/1", Handler::Back);
        assert!(matches!(sel.finish(), Err(RoomError::Repeated(_))));
    }

    #[test]
    fn an_empty_selector_is_refused() {
        let mut sel = Sel::new();
        sel.on("", Handler::Back);
        assert_eq!(sel.finish().unwrap_err(), RoomError::Empty);
    }

    #[test]
    fn an_action_must_be_in_the_catalogue() {
        let mut sel = Sel::new();
        sel.on("x", Handler::Act(Act::new("note.explode", json!({}))));
        assert_eq!(
            sel.finish().unwrap_err(),
            RoomError::UnknownAction("note.explode".into())
        );
    }

    #[test]
    fn a_set_action_takes_between_one_and_the_most_ids() {
        let set = ACTIONS
            .iter()
            .find(|each| each.target == Target::Set)
            .expect("the catalogue has set actions")
            .name();
        let mut none = Sel::new();
        none.on("a", Handler::Act(Act::new(&set, json!({ "ids": [] }))));
        assert!(matches!(none.finish(), Err(RoomError::TargetSet(_))));
        let mut many = Sel::new();
        let ids: Vec<String> = (0..=MAX_TARGETS).map(|n| n.to_string()).collect();
        many.on("a", Handler::Act(Act::new(&set, json!({ "ids": ids }))));
        assert!(matches!(many.finish(), Err(RoomError::TargetSet(_))));
        let mut one = Sel::new();
        one.on("a", Handler::Act(Act::new(&set, json!({ "ids": ["x"] }))));
        assert_eq!(one.finish().unwrap().len(), 1);
    }

    #[test]
    fn distinct_selectors_make_a_map_that_knows_them() {
        let mut sel = Sel::new();
        sel.on("a", Handler::Back);
        sel.anchor("b");
        let map = sel.finish().unwrap();
        assert!(map.get("a").is_some() && map.get("b").is_none());
        assert!(map.knows("b") && !map.knows("c"));
    }
}
