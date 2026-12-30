//! THE ROOM RUNTIME (app-plane §1, §6): one stack of room instances per tab. Rust keeps each
//! instance's kept state, builds its room, routes each `RoomEvent` through the handler map,
//! saves a room's place when another is pushed over it and restores it on pop, and reloads the
//! rooms whose read context a commit reaches.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};

use centraid_api_proto::core_v1 as wire;
use centraid_domain::read::ReadContext;
use wire::room_event::Kind as E;
use zeroize::Zeroize;

use super::door::Door;
use super::screen::{
    Build, Clock, Event, Input, Nav, Offer, Outcome, Parts, Registry, RoomScreen, Status,
};
use super::selector::{Handler, HandlerMap, RoomError};
use super::ui::{Place, Scroll, Ui};

/// How the shell should move to the room it is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Move {
    Replace,
    Push,
    Pop,
    Reload,
}

/// What closes after five idle minutes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Secret {
    Locker,
    Fill,
}

/// The room on top of a tab, as the shell draws it.
#[derive(Debug, Clone)]
pub struct Shown {
    pub tab: String,
    pub instance: u64,
    pub depth: u32,
    pub movement: Move,
    pub revision: u64,
    pub room: wire::Room,
}

impl Shown {
    #[must_use]
    pub fn wire(&self) -> wire::RoomShown {
        wire::RoomShown {
            instance: self.instance,
            depth: self.depth,
            transition: match self.movement {
                Move::Replace => wire::RoomTransition::Replace,
                Move::Push => wire::RoomTransition::Push,
                Move::Pop => wire::RoomTransition::Pop,
                Move::Reload => wire::RoomTransition::Reload,
            } as i32,
            room: Some(self.room.clone()),
            tab: self.tab.clone(),
            secure_epoch: 0,
            revision: self.revision,
        }
    }
}

/// What the runtime refuses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// No room is registered under this key.
    NoRoom(String),
    /// The instance is not an open room.
    NoInstance(u64),
    /// A room built a selector twice, or named an action the catalogue lacks.
    Room(RoomError),
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoRoom(key) => write!(f, "no room is registered as `{key}`"),
            Self::NoInstance(id) => write!(f, "room instance {id} is not open"),
            Self::Room(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for Refusal {}

impl From<RoomError> for Refusal {
    fn from(error: RoomError) -> Self {
        Self::Room(error)
    }
}

const SEARCH_FIELD: &str = "search";

/// The new-item editors whose versioned drafts may be reopened after a cold launch. Locker is
/// intentionally absent: its values are never kept in a draft.
const RESUMABLE_DRAFTS: &[(&str, &str)] = &[
    ("notebook", "notes/notebooks/new"),
    ("journal", "notes/new/journal"),
    ("folder", "docs/folders/new"),
    ("document", "docs/new-text"),
    ("person", "people/new"),
    ("event", "calendar/new"),
    ("calendar", "calendar/calendars/new"),
    ("txn", "money/new"),
    ("album", "photos/albums/new"),
    ("account", "money/account/new"),
    ("goal", "money/goals/new"),
    ("checkpoint", "money/account/"),
    ("category", "money/categories/new"),
    ("rule", "money/rules/new"),
    ("list", "people/lists/new"),
    ("task_list", "reminders/lists/new"),
    ("task_filter", super::reminders_filter::NEW_FILTER),
    ("place", "photos/places/new"),
    ("workout", "health/workouts/new"),
    ("reading", "health/reading/new"),
    ("task", super::reminders::NEW_TASK),
    (super::home_add::DRAFT, super::home_add::HOME_ADD),
];

fn one_route_segment(value: &str) -> bool {
    !value.is_empty()
        && !value.contains('/')
        && !value.contains('\\')
        && !value.chars().any(char::is_control)
}

fn valid_iso_day(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return false;
    }
    let Ok(year) = value[..4].parse::<u32>() else {
        return false;
    };
    let Ok(month) = value[5..7].parse::<u32>() else {
        return false;
    };
    let Ok(day) = value[8..10].parse::<u32>() else {
        return false;
    };
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let max = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    (1..=max).contains(&day)
}

/// A saved route is screen-authored, but device data can be malformed or stale. Keep it inside
/// the editor family for the record kind; the shell never chooses or guesses a route.
fn draft_route(kind: &str, fields: &serde_json::Map<String, serde_json::Value>) -> Option<String> {
    let (_, base) = RESUMABLE_DRAFTS.iter().find(|(known, _)| *known == kind)?;
    if let Some(route) = fields.get("route").and_then(serde_json::Value::as_str) {
        let valid = match kind {
            "folder" => {
                route == *base
                    || route
                        .strip_prefix("docs/folders/new/in/")
                        .is_some_and(one_route_segment)
            }
            "document" => {
                route == *base
                    || route
                        .strip_prefix("docs/new-text/in/")
                        .is_some_and(one_route_segment)
            }
            "event" => {
                route == *base
                    || route
                        .strip_prefix("calendar/new/")
                        .is_some_and(valid_iso_day)
            }
            "journal" => route
                .strip_prefix("notes/new/journal/")
                .is_some_and(valid_iso_day),
            "checkpoint" => route
                .strip_prefix("money/account/")
                .and_then(|tail| tail.strip_suffix("/checkpoint"))
                .is_some_and(one_route_segment),
            _ => route == *base,
        };
        if valid {
            return Some(route.to_owned());
        }
    }
    match kind {
        // A checkpoint editor belongs to one account. Never open the incomplete route family
        // root when a saved draft has lost its account context.
        "checkpoint" => fields
            .get("account_id")
            .and_then(serde_json::Value::as_str)
            .filter(|id| one_route_segment(id))
            .map(|id| format!("money/account/{id}/checkpoint")),
        "journal" => None,
        super::home_add::DRAFT if fields.get("closed") == Some(&serde_json::Value::Bool(true)) => {
            None
        }
        _ => Some((*base).to_owned()),
    }
}

fn newest_draft_route(door: &dyn Door) -> Option<String> {
    let vault = door.vault_id();
    if vault.is_empty() {
        return None;
    }
    RESUMABLE_DRAFTS
        .iter()
        .filter_map(|(kind, _)| {
            let raw = door.device_get(&format!("draft.{vault}.{kind}"))?;
            let value = serde_json::from_str::<serde_json::Value>(&raw).ok()?;
            if value.get("v").and_then(serde_json::Value::as_i64) != Some(1)
                || value.get("kind").and_then(serde_json::Value::as_str) != Some(kind)
            {
                return None;
            }
            let fields = value.get("fields")?.as_object()?;
            let saved_at = value.get("saved_at")?.as_i64()?;
            Some((saved_at, *kind, draft_route(kind, fields)?))
        })
        .max_by(|(time_a, kind_a, _), (time_b, kind_b, _)| {
            time_a.cmp(time_b).then_with(|| kind_a.cmp(kind_b))
        })
        .map(|(_, _, route)| route)
}

/// The first page of the app a room belongs to, when the room is a deeper page of it: where Back
/// leaves a page that was opened with nothing beneath it.
fn app_first_page(key: &str) -> Option<String> {
    let (app, _) = key.split_once('/')?;
    Some(
        if app == "person" {
            super::people::PEOPLE
        } else {
            app
        }
        .to_owned(),
    )
}

struct Entry {
    id: u64,
    depth: usize,
    hue_key: String,
    parent: Option<String>,
    parent_key: Option<String>,
    /// The room under this one is its own app's first page, whose name the room knows itself.
    over_own_root: bool,
    /// Opened from Home's plus: its save closes it onto Home.
    from_add: bool,
    screen: Box<dyn RoomScreen>,
    ui: Ui,
    /// Built before a vault was in front, so what it read of this phone was not the vault's.
    before_vault: bool,
    handlers: HandlerMap,
    reads: ReadContext,
    watched: std::collections::BTreeSet<&'static str>,
    covered: Option<Place>,
    restore: Option<Place>,
    status: Option<Status>,
    status_undo_generation: Option<u64>,
    /// Only an exact repeat of a picker result that just committed can reuse its receipt.
    committed_moment: Option<Box<(u64, wire::RoomChange)>>,
    /// A second control can have been tapped before the editor's new revision was drawn.
    /// Only revisions produced by this page may advance that pending tap.
    inline_revision: Option<(i64, i64)>,
    /// Only Undo of the creation that opened this entry can close it. A later star, tag or
    /// other edit has its own generation, even when its receipt appears in the same viewer.
    pop_on_undo_generation: Option<u64>,
    /// Shown for as long as the undo it was made at is the current one.
    offer: Option<(u64, Offer)>,
    preserve_status_on_read_failure: bool,
    last: Option<wire::Room>,
    /// The times `last` says.
    clocks: Vec<Clock>,
    pending: BTreeMap<u64, String>,
    deferred_effect_results: Vec<wire::ShellEffectResult>,
    outbox: Vec<wire::ShellEffect>,
    asked: u64,
    asking: Option<Asking>,
    /// The next page being asked for, and the one whose read failed: a tap on that one reads it again.
    turning: Option<String>,
    unread: Option<String>,
}

pub struct Rooms {
    locations: super::location::Pending,
    registry: Registry,
    stacks: BTreeMap<String, Vec<Entry>>,
    next: u64,
    revisions: AtomicU64,
    transitions: Vec<Shown>,
    cold_home_draft_checked: bool,
    /// What each page said to keep when its stack was replaced, by its key.
    kept: BTreeMap<String, String>,
    active_tab: Option<String>,
    /// When Centraid went to the background with Locker's lock delay running (the core clock's
    /// milliseconds); the lock is decided when the member returns.
    locker_left_ms: Option<i64>,
    /// The last room response used a live session. A separate status read can expire it.
    pub(super) locker_was_open: bool,
}

/// A question asked in place of the room until it is answered.
enum Asking {
    Discard(Handler),
    Sure(super::screen::Sure),
}

/// What the rest of an event leaves to do after a handler ran.
enum Then {
    Rebuild,
    RebuildAfterCommit,
    Nothing,
    Go(Nav),
    PushSearch {
        route: String,
        term: String,
        private: bool,
    },
}

impl Rooms {
    #[must_use]
    pub fn new(registry: Registry) -> Self {
        Self {
            registry,
            locations: super::location::Pending::default(),
            stacks: BTreeMap::new(),
            next: 1,
            revisions: AtomicU64::new(0),
            transitions: Vec::new(),
            cold_home_draft_checked: false,
            kept: BTreeMap::new(),
            active_tab: None,
            locker_left_ms: None,
            locker_was_open: false,
        }
    }

    /// Open the room `key` on `tab`: it is pushed over the tab's top room, or, with `root`, it
    /// replaces the whole stack.
    ///
    /// # Errors
    /// No room under the key, or a room that cannot be built.
    pub fn open(
        &mut self,
        door: &dyn Door,
        key: &str,
        tab: &str,
        root: bool,
    ) -> Result<Shown, Refusal> {
        let source_tab = self.active_tab.clone();
        if let Some(active) = &source_tab
            && let Some(entry) = self
                .stacks
                .get_mut(active)
                .and_then(|stack| stack.last_mut())
            && !finish_inline(entry, door)?
        {
            return Ok(self.shown(active, Move::Reload));
        }
        if self
            .active_tab
            .as_deref()
            .is_some_and(|active| active != tab)
        {
            for stack in self.stacks.values_mut() {
                for entry in stack {
                    if entry.screen.key().starts_with("chat/") {
                        clear_chat_entry(entry, None);
                    } else if entry.screen.key().starts_with("locker") {
                        clear_locker_entry(entry, None);
                    }
                }
            }
        }
        self.active_tab = Some(tab.to_owned());
        let asked_in = (root && key == super::chat::CHAT)
            .then(|| super::chat_draft::thread(door))
            .flatten();
        let key = asked_in.as_deref().unwrap_or(key);
        let shown = self.open_with_term(door, key, tab, root, None, source_tab.as_deref())?;
        // Home may initially render the welcome stage. Do not consume the cold-start check until
        // the actual Home room is shown (the welcome action replaces the same stack entry).
        if key == "home" && shown.room.key == super::shell::HOME && !self.cold_home_draft_checked {
            self.cold_home_draft_checked = true;
            if let Some(route) = newest_draft_route(door) {
                let resumed = self.open_with_term(door, &route, tab, false, None, None)?;
                self.transitions.push(resumed);
            }
        }
        Ok(shown)
    }

    pub(super) fn open_backup_notice(
        &mut self,
        door: &dyn Door,
        tab: &str,
    ) -> Result<Shown, Refusal> {
        let tab = self.active_tab.clone().unwrap_or_else(|| tab.to_owned());
        let opened = if self.depth(&tab) == 0 {
            Some(self.open(door, super::shell::HOME, &tab, true)?)
        } else {
            None
        };
        let entry = self
            .stacks
            .get_mut(&tab)
            .and_then(|stack| stack.last_mut())
            .ok_or_else(|| Refusal::NoRoom(super::shell::HOME.to_owned()))?;
        if finish_inline(entry, door)? {
            take_outcome(entry, super::shell::open_backup(), door);
        }
        Ok(opened.unwrap_or_else(|| self.shown(&tab, Move::Reload)))
    }

    fn open_with_term(
        &mut self,
        door: &dyn Door,
        key: &str,
        tab: &str,
        root: bool,
        term: Option<(&str, bool)>,
        source_tab: Option<&str>,
    ) -> Result<Shown, Refusal> {
        let key = if key.starts_with("locker/") && !door.locker_unlocked() {
            super::locker::LOCKER
        } else {
            key
        };
        let mut screen = self
            .registry
            .make(key)
            .ok_or_else(|| Refusal::NoRoom(key.to_owned()))?;
        let held = self.stacks.get(tab).map_or(0, Vec::len);
        let replace = root || held == 0;
        if replace {
            for entry in self.stacks.get(tab).into_iter().flatten() {
                let key = entry.screen.key();
                match entry.screen.kept() {
                    Some(kept) => self.kept.insert(key, kept),
                    None => self.kept.remove(&key),
                };
            }
        }
        if let Some(kept) = self.kept.get(key) {
            screen.take_up(kept);
        }
        let inherited_hue = (!replace)
            .then(|| self.stacks.get(tab).and_then(|stack| stack.last()))
            .flatten()
            .map(|entry| entry.hue_key.as_str())
            .unwrap_or_default();
        let hue_key = hue_key_for_room(key, inherited_hue);
        let beneath = (!replace)
            .then(|| self.stacks.get(tab))
            .flatten()
            .and_then(|stack| {
                stack
                    .iter()
                    .rev()
                    .filter_map(|entry| entry.last.as_ref())
                    .find(|room| room.kind() != wire::RoomKind::Sheet)
            });
        let over_own_root =
            beneath.is_some_and(|room| app_first_page(key).as_deref() == Some(room.key.as_str()));
        let parent = beneath
            .and_then(|room| room.header.as_ref())
            .map(|header| header.title.trim().to_owned())
            .filter(|title| !title.is_empty())
            .or_else(|| beneath.and_then(canvas_title))
            .or_else(|| {
                beneath
                    .filter(|room| room.key == super::first::WELCOME)
                    .map(|_| crate::strings::room::home_title(crate::strings::Locale::En))
            });
        let parent_key = beneath.map(|room| room.key.clone());
        let id = self.next;
        let mut ui = Ui::default();
        if key == super::chat::CHAT
            && let Some(source) = source_tab
                .and_then(|tab| self.stacks.get(tab))
                .and_then(|stack| stack.last())
            && source
                .last
                .as_ref()
                .is_some_and(|room| matches!(room.state, Some(wire::room::State::Ready(_))))
        {
            ui.chat_origin = source
                .ui
                .origin_for_chat(&source.screen.key(), &source.handlers);
        }
        if let Some((term, private)) = term {
            ui.set_term(term);
            ui.search_private = private;
        }
        let mut entry = Entry {
            id,
            depth: if replace { 1 } else { held + 1 },
            hue_key,
            parent,
            parent_key,
            over_own_root,
            from_add: false,
            screen,
            ui,
            before_vault: false,
            handlers: HandlerMap::default(),
            reads: ReadContext::new(),
            watched: std::collections::BTreeSet::new(),
            covered: None,
            restore: None,
            status: None,
            status_undo_generation: None,
            committed_moment: None,
            inline_revision: None,
            pop_on_undo_generation: None,
            offer: None,
            preserve_status_on_read_failure: false,
            last: None,
            clocks: Vec::new(),
            pending: BTreeMap::new(),
            deferred_effect_results: Vec::new(),
            outbox: Vec::new(),
            asked: 0,
            asking: None,
            turning: None,
            unread: None,
        };
        rebuild(&mut entry, door)?;
        Self::check_grant(&mut entry, door);
        self.next += 1;
        if !replace && let Some(stack) = self.stacks.get_mut(tab) {
            for old in stack {
                if old.screen.key().starts_with("chat/") {
                    clear_chat_entry(old, None);
                } else if old.screen.key().starts_with("locker") {
                    clear_locker_entry(old, None);
                }
            }
        }
        let stack = self.stacks.entry(tab.to_owned()).or_default();
        let movement = if replace {
            let locker_checks = stack
                .iter()
                .flat_map(|old| old.pending.values())
                .filter(|tag| is_owner_prompt(tag))
                .count();
            for entry in stack.iter() {
                door.search_cancel(entry.ui.search_channel);
                for tag in entry.pending.values() {
                    super::export::cleanup_pending(door, tag);
                }
            }
            for entry in stack.iter_mut() {
                if entry.screen.key().starts_with("chat/") {
                    clear_chat_entry(entry, None);
                } else if entry.screen.key().starts_with("locker") {
                    entry.screen.clear_ephemeral();
                    scrub_locker_snapshot(entry);
                }
                entry.pending.clear();
                entry.deferred_effect_results.clear();
            }
            for _ in 0..locker_checks {
                entry.asked += 1;
                let effect_id = (entry.id << 32) | entry.asked;
                entry.outbox.push(wire::ShellEffect {
                    effect_id,
                    kind: Some(wire::shell_effect::Kind::OwnerCheck(
                        wire::ShellOwnerCheck {
                            cancel: true,
                            ..wire::ShellOwnerCheck::default()
                        },
                    )),
                });
            }
            stack.clear();
            Move::Replace
        } else {
            if let Some(top) = stack.last_mut() {
                top.covered = Some(top.ui.place());
            }
            Move::Push
        };
        stack.push(entry);
        Ok(self.shown(tab, movement))
    }

    fn check_grant(entry: &mut Entry, door: &dyn Door) {
        let key = entry.screen.key();
        if let Some(check) = super::location::check(&key, door).or_else(|| super::fill::check(&key))
        {
            let _ = take_outcome(entry, check, door);
        }
    }

    fn shown(&self, tab: &str, movement: Move) -> Shown {
        let stack = &self.stacks[tab];
        self.shown_at(tab, stack.len() - 1, movement)
    }

    fn shown_at(&self, tab: &str, at: usize, movement: Move) -> Shown {
        let stack = &self.stacks[tab];
        let entry = &stack[at];
        Shown {
            tab: tab.to_owned(),
            instance: entry.id,
            depth: u32::try_from(at + 1).unwrap_or(u32::MAX),
            movement,
            revision: self
                .revisions
                .fetch_add(1, Ordering::Relaxed)
                .saturating_add(1),
            room: entry.last.clone().unwrap_or_default(),
        }
    }

    /// The effects the rooms asked for since the last call, in order.
    pub fn take_effects(&mut self) -> Vec<wire::ShellEffect> {
        self.stacks
            .values_mut()
            .flatten()
            .flat_map(|entry| std::mem::take(&mut entry.outbox))
            .collect()
    }

    /// Ordered additional navigation emitted by a deferred effect result during Back.
    pub fn take_transitions(&mut self) -> Vec<Shown> {
        std::mem::take(&mut self.transitions)
    }

    /// Drop every room instance before another vault is allowed to render through this runtime.
    ///
    /// This intentionally does not call room close actions: entries belong to the outgoing
    /// vault, while `door` already points at the incoming one. Pending exports are only removed
    /// through the core's generated-path cleanup, which checks the owning awake vault.
    pub fn reset_for_vault(&mut self, door: &dyn Door, old_vault_id: &str) -> Vec<Shown> {
        self.locations = super::location::Pending::default();
        // Draft resumes are a cold-start behavior. A foreground vault switch already owns the
        // Home rebuild and outgoing-vault draft cleanup, so it must not trigger the incoming
        // vault's editor as a navigation side effect.
        self.cold_home_draft_checked = true;
        let tabs: Vec<String> = if self.stacks.is_empty() {
            vec![super::host::DEFAULT_TAB.to_owned()]
        } else {
            self.stacks.keys().cloned().collect()
        };
        let pending_owner_checks = self
            .stacks
            .values()
            .flatten()
            .flat_map(|entry| entry.pending.iter())
            .filter(|(_, tag)| is_owner_prompt(tag))
            .count();

        for entry in self.stacks.values().flatten() {
            for tag in entry.pending.values() {
                super::export::cleanup_pending(door, tag);
            }
        }
        self.stacks.clear();
        self.locker_was_open = false;

        let mut shown = Vec::with_capacity(tabs.len());
        for tab in tabs {
            shown.push(
                self.open(door, "home", &tab, true)
                    .expect("Home is registered"),
            );
        }

        let Some(tab) = shown.first().map(|room| room.tab.as_str()) else {
            return shown;
        };
        let entry = self
            .stacks
            .get_mut(tab)
            .and_then(|stack| stack.last_mut())
            .expect("reset created a Home entry");
        for _ in 0..pending_owner_checks {
            queue_boundary_effect(
                entry,
                wire::shell_effect::Kind::OwnerCheck(wire::ShellOwnerCheck {
                    cancel: true,
                    ..Default::default()
                }),
            );
        }
        if !old_vault_id.is_empty() {
            queue_boundary_effect(
                entry,
                wire::shell_effect::Kind::ClipboardCopy(wire::ShellClipboardCopy {
                    owner_vault_id: old_vault_id.to_owned(),
                    clear_owned: true,
                    ..Default::default()
                }),
            );
        }
        shown
    }

    /// The depth of a tab's stack.
    #[must_use]
    pub fn depth(&self, tab: &str) -> usize {
        self.stacks.get(tab).map_or(0, Vec::len)
    }

    /// The room now on top of `tab`.
    #[must_use]
    pub fn top(&self, tab: &str) -> Option<Shown> {
        self.stacks
            .get(tab)
            .is_some_and(|stack| !stack.is_empty())
            .then(|| self.shown(tab, Move::Reload))
    }

    fn locate(&self, instance: u64) -> Result<(String, usize), Refusal> {
        self.stacks
            .iter()
            .find_map(|(tab, stack)| {
                stack
                    .iter()
                    .position(|entry| entry.id == instance)
                    .map(|at| (tab.clone(), at))
            })
            .ok_or(Refusal::NoInstance(instance))
    }

    /// One event from the shell. `None` when nothing the shell draws changed (a scroll report, a
    /// stale selector, an edit the field already holds).
    ///
    /// # Errors
    /// An instance that is not open, or a room that cannot be built.
    pub fn event(
        &mut self,
        door: &dyn Door,
        instance: u64,
        event: &wire::RoomEvent,
    ) -> Result<Option<Shown>, Refusal> {
        let instance = if let Some(E::EffectResult(result)) = &event.kind {
            if self.locations.accept(door, result) {
                return Ok(None);
            }
            self.stacks
                .values()
                .filter_map(|stack| stack.last())
                .find(|entry| {
                    entry
                        .pending
                        .get(&result.effect_id)
                        .is_some_and(|tag| tag.starts_with(super::location::CHECK))
                })
                .map_or(instance, |entry| entry.id)
        } else {
            instance
        };
        let (tab, at) = match self.locate(instance) {
            Ok(located) => located,
            Err(Refusal::NoInstance(_))
                if instance < self.next || matches!(&event.kind, Some(E::EffectResult(_))) =>
            {
                // A page the core already closed (a Save that popped its editor) still hears the
                // shell's last field edit or scroll; it has nothing left to change.
                return Ok(None);
            }
            Err(error) => return Err(error),
        };
        let top = self.stacks[&tab].len() - 1;
        if at != top {
            if let Some(E::EffectResult(result)) = &event.kind
                && let Some(entry) = self
                    .stacks
                    .get_mut(&tab)
                    .and_then(|stack| stack.get_mut(at))
                && entry.pending.contains_key(&result.effect_id)
                && !entry
                    .deferred_effect_results
                    .iter()
                    .any(|queued| queued.effect_id == result.effect_id)
            {
                entry.deferred_effect_results.push(result.clone());
            }
            return Ok(None);
        }
        if let Some(E::Minute(_)) = &event.kind {
            return Ok(self.minute(door, &tab));
        }
        let undo_generation = door.undo_generation();
        let (prior_status, prior_status_generation, undo_tap) = {
            let entry = &self.stacks[&tab][at];
            // A delayed timer or blur from a field we left must not finish the next one.
            if let Some(E::Tap(tap)) = &event.kind
                && tap.selector_id.starts_with("inline/")
                && !entry.ui.inline.continues(&tap.selector_id)
            {
                return Ok(None);
            }
            if let Some(E::Change(change)) = &event.kind
                && entry.ui.inline.active()
                && repeated_text(entry, change)
            {
                return Ok(None);
            }
            if let Some(E::Change(change)) = &event.kind
                && let Some((generation, saved)) = entry.committed_moment.as_deref()
                && *generation == undo_generation
                && entry.status_undo_generation == Some(undo_generation)
                && entry.status.as_ref().is_some_and(|status| status.undo)
                && saved == change
            {
                return Ok(None);
            }
            let undo_tap = matches!(
                event.kind.as_ref(),
                Some(E::Tap(tap))
                    if matches!(entry.handlers.get(&tap.selector_id), Some(Handler::Undo))
            );
            (entry.status.clone(), entry.status_undo_generation, undo_tap)
        };
        let then = {
            let entry = &mut self.stacks.get_mut(&tab).expect("located")[at];
            let leaving = leaves_inline(entry, event);
            // The Undo already on screen predates a write caused by losing focus.
            // Never let that same tap undo the just-finished title.
            if leaving && entry.ui.inline.refused() && requests_back(entry, event) {
                // An unchanged retry after a conflict can never succeed. The draft remains
                // available until the member explicitly discards it.
                entry.asking = Some(Asking::Discard(Handler::Back));
                Then::Rebuild
            } else if leaving
                && (!finish_inline(entry, door)?
                    || (undo_tap && door.undo_generation() != undo_generation))
            {
                Then::Rebuild
            } else {
                let saved = if leaving && door.undo_generation() != undo_generation {
                    entry.status.clone().zip(entry.status_undo_generation)
                } else {
                    None
                };
                let updated = after_inline(entry, event);
                let then = handle(entry, updated.as_ref().unwrap_or(event), door);
                // Back and opening another control clear old receipts. Keep the one
                // from this tap unless its action has already replaced the inverse.
                if entry.status.is_none()
                    && let Some((status, generation)) = saved
                    && generation == door.undo_generation()
                {
                    entry.status = Some(status);
                }
                then
            }
        };
        if let Some(entry) = self
            .stacks
            .get_mut(&tab)
            .and_then(|stack| stack.get_mut(at))
            && let Some(effect) = entry.outbox.last()
        {
            self.locations.track(door, effect, &mut entry.pending);
        }
        let next_undo_generation = door.undo_generation();
        if next_undo_generation != undo_generation {
            let committing = self.stacks[&tab][at].id;
            for entry in self.stacks.values_mut().flatten() {
                if entry.id != committing
                    && let Some(status) = entry.status.as_mut()
                {
                    status.undo = false;
                    entry.status_undo_generation = None;
                }
            }
            let entry = &mut self.stacks.get_mut(&tab).expect("located")[at];
            entry.status_undo_generation = entry
                .status
                .as_ref()
                .is_some_and(|status| status.undo)
                .then_some(next_undo_generation);
            entry.committed_moment = match &event.kind {
                Some(E::Change(change))
                    if entry.status_undo_generation.is_some()
                        && matches!(change.value, Some(wire::room_change::Value::Moment(_))) =>
                {
                    Some(Box::new((next_undo_generation, change.clone())))
                }
                _ => None,
            };
        } else if !undo_tap {
            let prior_undo_is_current = prior_status.as_ref().is_some_and(|status| status.undo)
                && prior_status_generation == Some(undo_generation);
            let entry = &mut self.stacks.get_mut(&tab).expect("located")[at];
            if prior_undo_is_current {
                // A navigation or no-op interaction cannot consume the current undo slot.
                match entry.status.as_mut() {
                    Some(status) if status.refused => entry.status_undo_generation = None,
                    Some(status) => {
                        status.undo = true;
                        entry.status_undo_generation = prior_status_generation;
                    }
                    None => {
                        entry.status.clone_from(&prior_status);
                        entry.status_undo_generation = prior_status_generation;
                    }
                }
            } else if let Some(status) = entry.status.as_mut()
                && status.undo
            {
                // A screen must not attach an older host inverse to a status that lacks a
                // matching generation on this room instance.
                status.undo = false;
                entry.status_undo_generation = None;
            }
        } else if prior_status.as_ref().is_some_and(|status| status.undo)
            && prior_status_generation == Some(undo_generation)
            && self.stacks[&tab][at]
                .status
                .as_ref()
                .is_some_and(|status| status.refused)
        {
            // A refused Undo leaves Core's inverse eligible. Keep the retry
            // attached to this refusal, but only while the generation still
            // matches the status that offered it.
            self.stacks.get_mut(&tab).expect("located")[at].status_undo_generation =
                prior_status_generation;
        }
        // The line is dismissed by navigation the member made (owner, W-8); only a line this
        // event wrote travels with it. The Undo slot itself stays in the core.
        if let Then::Go(nav) = &then
            && !matches!(nav, Nav::Stay)
            && next_undo_generation == undo_generation
            && self.stacks[&tab][at].status == prior_status
        {
            let entry = &mut self.stacks.get_mut(&tab).expect("located")[at];
            entry.status = None;
            entry.status_undo_generation = None;
        }
        let committed = next_undo_generation != undo_generation;
        let then = self.after_add(door, &tab, at, then, committed);
        match then {
            Then::Nothing => Ok(None),
            Then::PushSearch {
                route,
                term,
                private,
            } => self
                .open_with_term(door, &route, &tab, false, Some((&term, private)), None)
                .map(Some),
            Then::RebuildAfterCommit => {
                let entry = &mut self.stacks.get_mut(&tab).expect("located")[at];
                // The committing action owns the new Undo status it just produced.
                rebuild(entry, door)?;
                Ok(Some(self.shown(&tab, Move::Reload)))
            }
            Then::Rebuild => {
                let entry = &mut self.stacks.get_mut(&tab).expect("located")[at];
                // A sheet swiped away has already left the shell's screen: only a push puts
                // the question back up.
                let asking_over_sheet = entry.asking.is_some()
                    && entry
                        .last
                        .as_ref()
                        .is_some_and(|room| room.kind() == wire::RoomKind::Sheet);
                rebuild(entry, door)?;
                let movement = if asking_over_sheet {
                    Move::Push
                } else {
                    Move::Reload
                };
                Ok(Some(self.shown(&tab, movement)))
            }
            Then::Go(Nav::Stay) => Ok(None),
            Then::Go(nav) => self.navigate(door, &tab, at, nav).map(Some),
        }
    }

    /// The times on `tab`'s top room, said again from what it last read.
    fn minute(&mut self, door: &dyn Door, tab: &str) -> Option<Shown> {
        let entry = self.stacks.get_mut(tab)?.last_mut()?;
        let last = entry.last.as_mut()?;
        // The member has moved about the page since it came back to its place.
        last.restore = None;
        let mut told = std::borrow::Cow::Borrowed(&*last);
        for clock in &mut entry.clocks {
            clock(door, &mut told);
        }
        let std::borrow::Cow::Owned(told) = told else {
            return None;
        };
        if told == *last {
            return None;
        }
        *last = told;
        Some(self.shown(tab, Move::Reload))
    }

    /// Where an event in a room opened from Home's plus leads: Locker's wall opens the new item it
    /// was asked for once Locker is open, and a save closes onto Home.
    fn after_add(
        &mut self,
        door: &dyn Door,
        tab: &str,
        at: usize,
        then: Then,
        committed: bool,
    ) -> Then {
        let entry = &mut self.stacks.get_mut(tab).expect("located")[at];
        if !entry.from_add {
            return then;
        }
        let key = entry.screen.key();
        if key == super::locker::LOCKER && door.locker_unlocked() {
            return Then::Go(Nav::Swap(super::locker::NEW_ITEM.to_owned()));
        }
        let Some(status) = entry.status.as_mut().filter(|status| {
            committed && !status.refused && matches!(&then, Then::Go(nav) if *nav != Nav::Stay)
        }) else {
            return then;
        };
        if let Some(sentence) = super::home_add::sentence(&key) {
            status.sentence = sentence;
        }
        Then::Go(Nav::Pop)
    }

    fn navigate(
        &mut self,
        door: &dyn Door,
        tab: &str,
        from: usize,
        nav: Nav,
    ) -> Result<Shown, Refusal> {
        // A handler can ask for an effect and navigation in the same outcome (Locker Lock clears
        // its owned clipboard copy while replacing the stack with the wall). Carry those effects
        // onto the room the shell will actually show; the source entry may be dropped by Replace
        // or Pop before `take_effects` runs.
        let created = matches!(&nav, Nav::SwapCreated(_));
        let replace_status = if created || matches!(&nav, Nav::Replace(_) | Nav::Swap(_)) {
            self.stacks
                .get(tab)
                .and_then(|stack| stack.get(from))
                .map(|entry| (entry.status.clone(), entry.status_undo_generation))
        } else {
            None
        };
        let effects = self
            .stacks
            .get_mut(tab)
            .and_then(|stack| stack.get_mut(from))
            .map(|entry| std::mem::take(&mut entry.outbox))
            .unwrap_or_default();
        let from_drawer = self
            .stacks
            .get(tab)
            .and_then(|stack| stack.get(from))
            .is_some_and(|entry| entry.screen.key().starts_with(super::chat::THREADS));
        let shown = match nav {
            Nav::Push(key) => {
                let from_sheet = self
                    .stacks
                    .get(tab)
                    .and_then(|stack| stack.get(from))
                    .and_then(|entry| entry.last.as_ref())
                    .is_some_and(|room| room.kind() == wire::RoomKind::Sheet);
                let from_add = self.is_from_add(tab, from);
                let opened = self.open(door, &key, tab, false)?;
                if from_sheet
                    && !matches!(
                        opened.room.kind(),
                        wire::RoomKind::Sheet | wire::RoomKind::Stage
                    )
                    && let Some(stack) = self.stacks.get_mut(tab)
                    && from + 2 == stack.len()
                {
                    stack.remove(from);
                    stack[from].from_add = from_add;
                    self.shown(tab, Move::Push)
                } else {
                    opened
                }
            }
            Nav::Ask(question) => self.open_with_term(
                door,
                super::chat::CHAT,
                tab,
                from_drawer,
                Some((&question, false)),
                Some(tab),
            )?,
            Nav::Replace(key) => self.open(door, &key, tab, true)?,
            Nav::Swap(key) | Nav::SwapCreated(key) => {
                let from_add = self.is_from_add(tab, from);
                self.swap(door, tab, from, &key, None, from_add)?
            }
            Nav::Add { route, words } => {
                self.swap(door, tab, from, &route, words.as_deref(), true)?
            }
            Nav::Pop => self.pop(door, tab)?,
            Nav::Answer(answer) => {
                if let Some(under) = from.checked_sub(1)
                    && let Some(entry) = self
                        .stacks
                        .get_mut(tab)
                        .and_then(|stack| stack.get_mut(under))
                {
                    entry.screen.on_answer(door, &answer);
                }
                self.pop(door, tab)?
            }
            Nav::Leave(id) => self.leave(door, tab, &id)?,
            Nav::Stay | Nav::Sure(_) => self
                .top(tab)
                .ok_or_else(|| Refusal::NoRoom("the active tab has no room".to_owned()))?,
        };
        let shown = match replace_status {
            Some(carried) => self
                .carry_status(door, tab, carried, shown.movement)?
                .unwrap_or(shown),
            None => shown,
        };
        if created && let Some(entry) = self.stacks.get_mut(tab).and_then(|stack| stack.last_mut())
        {
            entry.pop_on_undo_generation = entry.status_undo_generation;
        }
        if !effects.is_empty()
            && let Some(entry) = self
                .stacks
                .get_mut(tab)
                .and_then(|stack| stack.iter_mut().find(|entry| entry.id == shown.instance))
        {
            entry.outbox.extend(effects);
        }
        Ok(shown)
    }

    fn is_from_add(&self, tab: &str, at: usize) -> bool {
        self.stacks
            .get(tab)
            .and_then(|stack| stack.get(at))
            .is_some_and(|entry| entry.from_add)
    }

    fn swap(
        &mut self,
        door: &dyn Door,
        tab: &str,
        from: usize,
        key: &str,
        words: Option<&str>,
        from_add: bool,
    ) -> Result<Shown, Refusal> {
        let parent = self
            .stacks
            .get(tab)
            .and_then(|stack| stack.get(from))
            .map(|entry| {
                (
                    entry.parent.clone(),
                    entry.parent_key.clone(),
                    entry.over_own_root,
                )
            });
        if words.is_some()
            && let Some((kind, _)) = RESUMABLE_DRAFTS.iter().find(|(_, base)| *base == key)
        {
            super::draft::clear(door, kind);
        }
        let opened = self.open(door, key, tab, false)?;
        let Some(stack) = self
            .stacks
            .get_mut(tab)
            .filter(|stack| from + 2 == stack.len())
        else {
            return Ok(opened);
        };
        stack.remove(from);
        if let Some(entry) = stack.last_mut() {
            if let Some((parent, parent_key, over_own_root)) = parent {
                entry.parent = parent;
                entry.parent_key = parent_key;
                entry.over_own_root = over_own_root;
            }
            entry.from_add = from_add;
            if let Some(words) = words {
                let mut event = Event {
                    ui: &mut entry.ui,
                    door,
                };
                entry.screen.take_words(&mut event, words);
            }
            rebuild(entry, door)?;
        }
        Ok(self.shown(tab, Move::Push))
    }

    /// The status line a room had when it was replaced, shown on the room that replaced it.
    fn carry_status(
        &mut self,
        door: &dyn Door,
        tab: &str,
        (status, undo_generation): (Option<Status>, Option<u64>),
        movement: Move,
    ) -> Result<Option<Shown>, Refusal> {
        let Some(status) = status else {
            return Ok(None);
        };
        let Some(entry) = self.stacks.get_mut(tab).and_then(|stack| stack.last_mut()) else {
            return Ok(None);
        };
        entry.status = Some(status);
        entry.status_undo_generation = undo_generation;
        entry.preserve_status_on_read_failure = true;
        rebuild(entry, door)?;
        Ok(Some(self.shown(tab, movement)))
    }

    fn leave(&mut self, door: &dyn Door, tab: &str, id: &str) -> Result<Shown, Refusal> {
        let about = |entry: &Entry| entry.screen.key().split('/').any(|part| part == id);
        let stack = self.stacks.get_mut(tab).expect("popped tab exists");
        while stack.len() > 2 && about(&stack[stack.len() - 2]) {
            stack.remove(stack.len() - 2);
        }
        let shown = self.pop(door, tab)?;
        if self.stacks[tab].last().is_some_and(about) {
            return self.pop(door, tab);
        }
        Ok(shown)
    }

    fn pop(&mut self, door: &dyn Door, tab: &str) -> Result<Shown, Refusal> {
        let stack = self.stacks.get_mut(tab).expect("popped tab exists");
        if stack.len() > 1 {
            let cancel = stack.last_mut().map_or_else(Vec::new, |entry| {
                if entry.screen.key().starts_with("chat/") {
                    for tag in entry.pending.values() {
                        super::export::cleanup_pending(door, tag);
                    }
                    entry.screen.clear_ephemeral();
                    scrub_secret_snapshot(entry);
                    entry.deferred_effect_results.clear();
                    cancel_owner_prompts(entry)
                } else if entry.screen.key().starts_with("locker") {
                    for tag in entry.pending.values() {
                        super::export::cleanup_pending(door, tag);
                    }
                    entry.screen.clear_ephemeral();
                    scrub_locker_snapshot(entry);
                    entry.deferred_effect_results.clear();
                    cancel_owner_prompts(entry)
                } else {
                    Vec::new()
                }
            });
            if let Some(entry) = stack.last() {
                for tag in entry.pending.values() {
                    super::export::cleanup_pending(door, tag);
                }
            }
            let popped = stack.pop();
            if let Some(entry) = &popped {
                door.search_cancel(entry.ui.search_channel);
            }
            let popped_status = popped.as_ref().and_then(|entry| entry.status.clone());
            let popped_undo_generation = popped
                .as_ref()
                .and_then(|entry| entry.status_undo_generation);
            let popped_offer = popped.as_ref().and_then(|entry| entry.offer.clone());
            if let Some(entry) = stack.last_mut() {
                if popped_status.is_some() {
                    entry.status = popped_status;
                    entry.status_undo_generation = popped_undo_generation;
                    entry.offer = popped_offer;
                    entry.preserve_status_on_read_failure = true;
                }
                entry.restore = entry.covered.take();
                if let Some(place) = entry.restore.clone() {
                    entry.ui.restore(&place);
                }
                entry.outbox.extend(cancel);
                rebuild(entry, door)?;
            }
            let uncovered = stack
                .last()
                .map(|entry| entry.id)
                .expect("pop reveals a parent");
            let replayed = self.replay_deferred_effect_results(door, tab)?;
            let stack = &self.stacks[tab];
            let parent_at = stack
                .iter()
                .position(|entry| entry.id == uncovered)
                .expect("the revealed room remains open");
            let shown = self.shown_at(tab, parent_at, Move::Pop);
            self.transitions.extend(
                replayed
                    .into_iter()
                    .skip_while(|updated| updated.movement == Move::Reload),
            );
            return Ok(shown);
        }
        let first_page = stack
            .last()
            .filter(|entry| {
                entry.last.as_ref().is_some_and(|room| {
                    room.kind() == wire::RoomKind::PushedPage
                        || (room.kind() == wire::RoomKind::Sheet
                            // A confirmed discard leaves the question as the last frame.
                            && (entry.screen.leaves_for_app_page() || entry.ui.inline.refused()))
                })
            })
            .and_then(|entry| app_first_page(&entry.screen.key()))
            .filter(|first| self.registry.make(first).is_some());
        if let Some(first) = first_page {
            let carried = self
                .stacks
                .get(tab)
                .and_then(|stack| stack.last())
                .map(|entry| (entry.status.clone(), entry.status_undo_generation));
            let shown = self.open_with_term(door, &first, tab, true, None, None)?;
            return match carried {
                Some(carried) => Ok(self
                    .carry_status(door, tab, carried, shown.movement)?
                    .unwrap_or(shown)),
                None => Ok(shown),
            };
        }
        let stack = self.stacks.get_mut(tab).expect("popped tab exists");
        if let Some(entry) = stack.last_mut() {
            // A root editor can commit and return Pop in one event. Keep that outcome's status
            // (including Undo) visible by rebuilding the still-root room before showing it.
            entry.preserve_status_on_read_failure = entry.status.is_some();
            rebuild(entry, door)?;
        }
        Ok(self.shown(tab, Move::Reload))
    }

    fn replay_deferred_effect_results(
        &mut self,
        door: &dyn Door,
        tab: &str,
    ) -> Result<Vec<Shown>, Refusal> {
        let mut shown = Vec::new();
        loop {
            let Some((instance, result)) = self.stacks.get_mut(tab).and_then(|stack| {
                let entry = stack.last_mut()?;
                let result = entry.deferred_effect_results.first()?.clone();
                entry.deferred_effect_results.remove(0);
                Some((entry.id, result))
            }) else {
                return Ok(shown);
            };
            let event = wire::RoomEvent {
                kind: Some(E::EffectResult(result)),
            };
            let transitions_at = self.transitions.len();
            if let Some(updated) = self.event(door, instance, &event)? {
                shown.push(updated);
            }
            shown.extend(self.transitions.split_off(transitions_at));
        }
    }

    /// A commit wrote `tables`: every top room whose reads reach them is built again and shown;
    /// a covered room is built again when it is uncovered, as every popped room is.
    pub fn changed<'a>(
        &mut self,
        door: &dyn Door,
        tables: impl IntoIterator<Item = &'a str>,
    ) -> Vec<Shown> {
        let written: Vec<&str> = tables.into_iter().collect();
        let search_completions: Vec<_> = written
            .iter()
            .filter_map(|s| {
                s.strip_prefix("search_complete:")
                    .and_then(|s| s.parse::<u64>().ok())
            })
            .collect();
        let mut shown = Vec::new();
        let tabs: Vec<String> = self.stacks.keys().cloned().collect();
        for tab in tabs {
            let stack = self.stacks.get_mut(&tab).expect("listed");
            let Some(last) = stack.len().checked_sub(1) else {
                continue;
            };
            let mut top_changed = false;
            let mut results_due = false;
            for (index, entry) in stack.iter_mut().enumerate() {
                let secret_source_changed = entry.screen.key().starts_with("chat/")
                    && written
                        .iter()
                        .any(|table| matches!(*table, "locker_item_field" | "message_part"));
                if secret_source_changed {
                    clear_chat_entry(entry, Some(door));
                }
                let channel = entry.ui.search_channel;
                if search_completions.contains(&channel) && door.search_ready(channel) {
                    results_due |= index == last;
                }
                for change in &written {
                    results_due |= entry.ui.search_changed(change) && index == last;
                }
                if entry.reads.intersects(written.iter().copied())
                    || entry.watched.iter().any(|table| written.contains(table))
                    || secret_source_changed
                {
                    if entry.before_vault
                        && !door.opening()
                        && let Some(screen) = self.registry.make(&entry.screen.key())
                    {
                        entry.screen = screen;
                        entry.ui = Ui::default();
                    }
                    entry.screen.invalidate_reads();
                    top_changed |= index == last;
                }
            }
            if top_changed || results_due {
                let entry = stack.last_mut().expect("nonempty stack");
                let before = (!top_changed).then(|| entry.last.clone());
                if rebuild(entry, door).is_ok() && before.is_none_or(|room| room != entry.last) {
                    shown.push(self.shown(&tab, Move::Reload));
                }
            }
        }
        shown
    }

    /// The assistant's stream: every room that hears it is told, and each top room that asks is
    /// drawn again.
    pub fn assist(&mut self, door: &dyn Door, event: &wire::AssistEvent) -> Vec<Shown> {
        self.tell_each(door, |screen, e| screen.on_assist(e, event))
    }

    /// The phone's facts or a transfer's progress moved.
    pub fn device(&mut self, door: &dyn Door) -> Vec<Shown> {
        self.tell_each(door, |screen, e| screen.on_device(e))
    }

    fn tell_each(
        &mut self,
        door: &dyn Door,
        mut tell: impl FnMut(&mut dyn RoomScreen, &mut Event<'_>) -> Option<Outcome>,
    ) -> Vec<Shown> {
        let mut shown = Vec::new();
        let tabs: Vec<String> = self.stacks.keys().cloned().collect();
        for tab in tabs {
            let stack = self.stacks.get_mut(&tab).expect("listed");
            let Some(last) = stack.len().checked_sub(1) else {
                continue;
            };
            let mut top_changed = false;
            for (index, entry) in stack.iter_mut().enumerate() {
                let outcome = {
                    let mut e = Event {
                        ui: &mut entry.ui,
                        door,
                    };
                    tell(entry.screen.as_mut(), &mut e)
                };
                if let Some(outcome) = outcome {
                    take_outcome(entry, outcome, door);
                    top_changed |= index == last;
                }
            }
            if top_changed {
                let entry = stack.last_mut().expect("nonempty stack");
                if rebuild(entry, door).is_ok() {
                    shown.push(self.shown(&tab, Move::Reload));
                }
            }
        }
        shown
    }

    /// A pending redraw or edit can finish after its deadline. Return only the new wall on
    /// affected tabs and leave other tabs' updates intact.
    pub(super) fn retire_expired_locker(&mut self, door: &dyn Door, shown: &mut Vec<Shown>) {
        if self.locker_was_open && !door.locker_unlocked() {
            for wall in self.lock_locker(door) {
                shown.retain(|page| page.tab != wall.tab);
                shown.push(wall);
            }
        }
    }

    fn wipe_locker_rooms(&mut self, door: &dyn Door) -> Vec<String> {
        self.locker_was_open = false;
        let tabs: Vec<String> = self.stacks.keys().cloned().collect();
        for tab in &tabs {
            let Some(stack) = self.stacks.get_mut(tab) else {
                continue;
            };
            let Some(first_locker) = stack
                .iter()
                .position(|entry| entry.screen.key().starts_with("locker"))
            else {
                continue;
            };
            for entry in &mut stack[first_locker..] {
                for tag in entry.pending.values() {
                    super::export::cleanup_pending(door, tag);
                }
                entry.screen.clear_ephemeral();
                scrub_locker_snapshot(entry);
                entry.deferred_effect_results.clear();
            }
            let owner_checks: usize = stack[first_locker..]
                .iter()
                .flat_map(|entry| entry.pending.iter())
                .filter(|(_, tag)| is_owner_prompt(tag))
                .count();
            let mut suffix = stack.split_off(first_locker);
            let Some(mut entry) = suffix.drain(..1).next() else {
                continue;
            };
            let mut preserved = Vec::new();
            for mut removed in suffix.drain(..) {
                if !removed.screen.key().starts_with("locker") {
                    removed.parent =
                        Some(crate::strings::locker::title(crate::strings::Locale::En));
                    removed.parent_key = Some(super::locker::LOCKER.to_owned());
                    preserved.push(removed);
                }
            }
            entry.pending.clear();
            entry.outbox.clear();
            for _ in 0..owner_checks {
                entry.asked += 1;
                let effect_id = (entry.id << 32) | entry.asked;
                entry.outbox.push(wire::ShellEffect {
                    effect_id,
                    kind: Some(wire::shell_effect::Kind::OwnerCheck(
                        wire::ShellOwnerCheck {
                            cancel: true,
                            ..wire::ShellOwnerCheck::default()
                        },
                    )),
                });
            }
            let Some(screen) = self.registry.make(super::locker::LOCKER) else {
                stack.push(entry);
                stack.extend(preserved);
                continue;
            };
            entry.screen = screen;
            entry.ui = Ui::default();
            entry.handlers = HandlerMap::default();
            entry.reads = ReadContext::new();
            entry.watched.clear();
            entry.status = None;
            entry.last = None;
            entry.asking = None;
            stack.push(entry);
            stack.extend(preserved);
        }
        tabs
    }

    fn rebuild_locker_rooms(
        &mut self,
        door: &dyn Door,
        tabs: &[String],
        force_wall: bool,
    ) -> Vec<Shown> {
        for tab in tabs {
            if let Some(entry) = self
                .stacks
                .get_mut(tab)
                .and_then(|stack| stack.last_mut())
                .filter(|entry| entry.screen.key().starts_with("locker"))
            {
                if force_wall {
                    entry.screen.force_locked_wall();
                }
                let _ = rebuild(entry, door);
            }
        }
        tabs.iter()
            .filter(|tab| {
                self.stacks.get(*tab).is_some_and(|stack| {
                    stack
                        .last()
                        .is_some_and(|entry| entry.screen.key().starts_with("locker"))
                })
            })
            .map(|tab| self.shown(tab, Move::Reload))
            .collect()
    }

    /// Whose five idle minutes `event` starts again, if it is the member's own input there.
    pub(super) fn secret_input(&self, instance: u64, event: &wire::RoomEvent) -> Option<Secret> {
        let entry = self
            .active_tab
            .as_ref()
            .and_then(|tab| self.stacks.get(tab))
            .and_then(|stack| stack.last())
            .filter(|entry| entry.id == instance)?;
        let room = entry.last.as_ref().filter(|room| room.secure)?;
        let secret = if room.key.starts_with(centraid_core::locker_fill::ROOM) {
            Secret::Fill
        } else if self.locker_left_ms.is_none()
            && (room.key == super::locker::LOCKER || room.key.starts_with("locker/"))
        {
            Secret::Locker
        } else {
            return None;
        };
        let counts = match &event.kind {
            Some(E::Tap(tap)) => entry
                .handlers
                .get(&tap.selector_id)
                .is_some_and(|handler| !matches!(handler, Handler::NextPage(_))),
            Some(E::Change(change)) => matches!(
                entry.handlers.get(&change.selector_id),
                Some(Handler::Field(_) | Handler::SearchTerm | Handler::Tag(_))
            ),
            _ => false,
        };
        counts.then_some(secret)
    }

    /// Close every page over another app, and give what cancels the owner check one waits on.
    pub(super) fn close_fill(&mut self) -> Vec<wire::ShellEffect> {
        let is_fill = |entry: &Entry| {
            entry
                .screen
                .key()
                .starts_with(centraid_core::locker_fill::ROOM)
        };
        let mut cancelled = Vec::new();
        for stack in self.stacks.values_mut() {
            for entry in stack.iter_mut().filter(|entry| is_fill(entry)) {
                entry.screen.clear_ephemeral();
                scrub_secret_snapshot(entry);
                cancelled.extend(cancel_owner_prompts(entry));
            }
            stack.retain(|entry| !is_fill(entry));
        }
        self.stacks.retain(|_, stack| !stack.is_empty());
        if self
            .active_tab
            .as_ref()
            .is_some_and(|tab| !self.stacks.contains_key(tab))
        {
            self.active_tab = None;
        }
        cancelled
    }

    /// Draw the pages over another app again.
    pub(super) fn redraw_fill(&mut self, door: &dyn Door) -> Vec<Shown> {
        let tabs: Vec<String> = self
            .stacks
            .iter_mut()
            .filter_map(|(tab, stack)| {
                let entry = stack.last_mut()?;
                (entry
                    .screen
                    .key()
                    .starts_with(centraid_core::locker_fill::ROOM)
                    && rebuild(entry, door).is_ok())
                .then(|| tab.clone())
            })
            .collect();
        tabs.iter()
            .map(|tab| self.shown(tab, Move::Reload))
            .collect()
    }

    /// Whether a page that shows what an import file holds is still open.
    pub fn reviews_an_import(&self) -> bool {
        self.stacks
            .values()
            .flatten()
            .any(|entry| entry.screen.key().starts_with(super::locker_import::REVIEW))
    }

    pub fn lock_locker(&mut self, door: &dyn Door) -> Vec<Shown> {
        self.clear_chat_ephemeral(door);
        let tabs = self.wipe_locker_rooms(door);
        self.rebuild_locker_rooms(door, &tabs, false)
    }

    /// Keep the already locked wall visible if the core reports a background relock failure.
    pub fn report_locker_lock_failure(&mut self) -> Vec<Shown> {
        let tabs: Vec<String> = self.stacks.keys().cloned().collect();
        for tab in &tabs {
            let Some(entry) = self
                .stacks
                .get_mut(tab)
                .and_then(|stack| stack.last_mut())
                .filter(|entry| entry.screen.key().starts_with("locker"))
            else {
                continue;
            };
            let sentence = crate::strings::room::act_refused(crate::strings::Locale::En);
            entry.status = Some(Status {
                sentence: sentence.clone(),
                undo: false,
                refused: true,
                seq: 0,
            });
            if let Some(room) = entry.last.as_mut() {
                room.status_line = Some(wire::RoomStatusLine {
                    sentence,
                    refused: true,
                    ..wire::RoomStatusLine::default()
                });
            }
        }
        tabs.into_iter()
            .filter_map(|tab| {
                self.stacks
                    .get(&tab)
                    .is_some_and(|stack| {
                        stack
                            .last()
                            .is_some_and(|entry| entry.screen.key().starts_with("locker"))
                    })
                    .then(|| self.shown(&tab, Move::Reload))
            })
            .collect()
    }

    /// Drop Locker room state before attempting the core lock, and keep its wall on failure.
    pub fn background_lock_locker<E>(
        &mut self,
        door: &dyn Door,
        lock: impl FnOnce() -> Result<(), E>,
    ) -> Vec<Shown> {
        self.clear_chat_ephemeral(door);
        let tabs = self.wipe_locker_rooms(door);
        let failed = lock().is_err();
        let mut shown = self.rebuild_locker_rooms(door, &tabs, failed);
        if failed {
            // Refresh the refusal onto the just-rebuilt forced wall. This remains closed even
            // when a failing test Door (or a future forwarding error) still reports unlocked.
            shown = self.report_locker_lock_failure();
        }
        shown
    }

    /// Centraid went to the background: lock now, or, when the member chose "After 1 minute",
    /// drop what is revealed and note the time, leaving the key until the member returns.
    pub fn background<E>(
        &mut self,
        door: &dyn Door,
        lock: impl FnOnce() -> Result<(), E>,
    ) -> Vec<Shown> {
        self.locations = super::location::Pending::default();
        // Finish the active field even when the shell was suspended before its debounce fired.
        // Keep a refused draft in the existing room. Locker must lock regardless of the result.
        if let Some(entry) = self
            .active_tab
            .as_ref()
            .and_then(|tab| self.stacks.get_mut(tab))
            .and_then(|stack| stack.last_mut())
        {
            let _ = finish_inline(entry, door);
        }
        let delay = super::shell::locker_lock_delay_ms(door);
        if delay == 0 || !door.locker_unlocked() {
            self.locker_left_ms = None;
            return self.background_lock_locker(door, lock);
        }
        self.locker_left_ms.get_or_insert_with(|| door.now_ms());
        self.clear_chat_ephemeral(door);
        self.clear_locker_ephemeral(door);
        Vec::new()
    }

    /// The member returned: relock first when the delay ran out while away, then rebuild.
    pub fn returned<E>(
        &mut self,
        door: &dyn Door,
        lock: impl FnOnce() -> Result<(), E>,
    ) -> Vec<Shown> {
        let expired = self.locker_left_ms.take().is_some_and(|left| {
            door.now_ms().saturating_sub(left) >= super::shell::locker_lock_delay_ms(door)
        });
        let removed = door.locker_unlocked()
            && door.platform() == "android"
            && door.biometry() == "unsecured";
        if expired || removed {
            let _ = self.background_lock_locker(door, lock);
        }
        self.foreground(door)
    }

    /// The phone's facts a room words itself by (its 12 or 24 hour clock) changed: each tab's top
    /// room is built again, the rest when they next come forward.
    pub fn redraw(&mut self, door: &dyn Door) -> Vec<Shown> {
        let tabs: Vec<String> = self.stacks.keys().cloned().collect();
        let mut shown = Vec::new();
        for tab in tabs {
            let Some(entry) = self.stacks.get_mut(&tab).and_then(|stack| stack.last_mut()) else {
                continue;
            };
            if rebuild(entry, door).is_ok() {
                shown.push(self.shown(&tab, Move::Reload));
            }
        }
        shown
    }

    /// Rebuild each tab's authoritative top room after a shell returns to the foreground.
    pub fn foreground(&mut self, door: &dyn Door) -> Vec<Shown> {
        self.clear_chat_ephemeral(door);
        self.clear_locker_ephemeral(door);
        let tabs: Vec<String> = self.stacks.keys().cloned().collect();
        for tab in &tabs {
            let Some(stack) = self.stacks.get_mut(tab) else {
                continue;
            };
            let Some(entry) = stack.last_mut() else {
                continue;
            };
            let _ = rebuild(entry, door);
            Self::check_grant(entry, door);
        }
        tabs.into_iter()
            .filter_map(|tab| {
                self.stacks
                    .get(&tab)
                    .is_some_and(|stack| !stack.is_empty())
                    .then(|| self.shown(&tab, Move::Reload))
            })
            .collect()
    }

    fn clear_chat_ephemeral(&mut self, door: &dyn Door) {
        for stack in self.stacks.values_mut() {
            for entry in stack {
                if entry.screen.key().starts_with("chat/") {
                    clear_chat_entry(entry, Some(door));
                }
            }
        }
    }

    fn clear_locker_ephemeral(&mut self, door: &dyn Door) {
        for stack in self.stacks.values_mut() {
            for entry in stack {
                if entry.screen.key().starts_with("locker") {
                    clear_locker_entry(entry, Some(door));
                }
            }
        }
    }
}

fn queue_boundary_effect(entry: &mut Entry, kind: wire::shell_effect::Kind) {
    entry.asked += 1;
    entry.outbox.push(wire::ShellEffect {
        effect_id: (entry.id << 32) | entry.asked,
        kind: Some(kind),
    });
}

/// Reject repeated input before changing focus, including from a tag field.
/// An inline field may have a new selector since the sequence was acknowledged.
fn repeated_text(entry: &Entry, change: &wire::RoomChange) -> bool {
    if !matches!(change.value, Some(wire::room_change::Value::Text(_))) {
        return false;
    }
    let selector = change.selector_id.as_str();
    let name = match entry.handlers.get(selector) {
        Some(Handler::Field(name)) => name.as_str(),
        None if selector.starts_with("field/inline/") => {
            let Some((name, _)) = selector.trim_start_matches("field/").rsplit_once('/') else {
                return false;
            };
            name
        }
        _ => return false,
    };
    entry
        .ui
        .fields
        .get(name)
        .is_some_and(|f| change.seq <= f.seq())
}

fn requests_back(entry: &Entry, event: &wire::RoomEvent) -> bool {
    match event.kind.as_ref() {
        Some(E::Dismissed(_)) => true,
        Some(E::Tap(tap)) => matches!(entry.handlers.get(&tap.selector_id), Some(Handler::Back)),
        _ => false,
    }
}

fn leaves_inline(entry: &Entry, event: &wire::RoomEvent) -> bool {
    if !entry.ui.inline.active() || entry.asking.is_some() {
        return false;
    }
    let selector = match &event.kind {
        Some(E::Dismissed(_)) => return true,
        Some(E::Tap(tap)) => &tap.selector_id,
        Some(E::Change(change)) => &change.selector_id,
        _ => return false,
    };
    if entry.ui.inline.continues(selector) {
        return false;
    }
    match entry.handlers.get(selector) {
        Some(Handler::NextPage(_)) => false,
        Some(_) => true,
        // An obsolete callback cannot finish the draft. A picker may still be valid
        // across revisions written by this editor while the picker was open.
        None => after_inline(entry, event).is_some(),
    }
}

fn remember_inline(entry: &mut Entry, start: Option<i64>) {
    if let (Some(initial), Some(current)) = (start, entry.ui.inline.revision())
        && initial != current
    {
        entry.inline_revision = Some((initial, current));
    }
}

fn finish_inline(entry: &mut Entry, door: &dyn Door) -> Result<bool, Refusal> {
    let start = entry.ui.inline.initial_revision();
    let Some(outcome) = super::inline::finish(&mut entry.ui, door) else {
        return Ok(true);
    };
    let refused = outcome.status.as_ref().is_some_and(|status| status.refused);
    if !refused {
        remember_inline(entry, start);
    }
    if let Some(status) = &outcome.status {
        entry.status_undo_generation = status.undo.then(|| door.undo_generation());
    }
    take_outcome(entry, outcome, door);
    rebuild(entry, door)?;
    Ok(!refused)
}

/// A tap and blur can arrive in either order. Never upgrade a selector to a revision
/// read from the vault. The latest write from this editor must still be on the page.
fn after_inline(entry: &Entry, event: &wire::RoomEvent) -> Option<wire::RoomEvent> {
    let (start, current) = entry.inline_revision?;
    let selector = match event.kind.as_ref()? {
        E::Tap(tap) => &tap.selector_id,
        E::Change(change) => &change.selector_id,
        _ => return None,
    };
    if entry.handlers.get(selector).is_some()
        || !(selector.starts_with("fact/") || selector.starts_with("field/inline/"))
    {
        return None;
    }
    let (prefix, token) = selector.rsplit_once('/')?;
    // Every write in this interval used its predecessor as the expected revision.
    // A control can have opened between two successful autosaves.
    if !(start..current).contains(&token.parse::<i64>().ok()?) {
        return None;
    }
    let replacement = format!("{prefix}/{current}");
    entry.handlers.get(&replacement)?;
    let mut updated = event.clone();
    match updated.kind.as_mut()? {
        E::Tap(tap) => tap.selector_id = replacement,
        E::Change(change) => change.selector_id = replacement,
        _ => return None,
    }
    Some(updated)
}

fn handle(entry: &mut Entry, event: &wire::RoomEvent, door: &dyn Door) -> Then {
    match &event.kind {
        Some(E::Scrolled(scrolled)) => {
            entry.ui.scrolled(Scroll {
                anchor: scrolled.anchor_selector_id.clone(),
                fraction_milli: scrolled.anchor_fraction_milli.min(999),
            });
            Then::Nothing
        }
        Some(E::EffectResult(result)) => match entry.pending.remove(&result.effect_id) {
            Some(tag) => own(entry, &tag, &Input::Effect(result.clone()), door),
            None => Then::Nothing,
        },
        Some(E::Tap(tap)) => {
            let sends = match entry.handlers.get(&tap.field_selector_id) {
                Some(Handler::Field(name)) => {
                    let name = name.clone();
                    entry.ui.fields.sent(&name, tap.seq);
                    true
                }
                _ => false,
            };
            if leaves_edits(entry, &tap.selector_id, door) {
                return ask_to_discard(entry);
            }
            match dispatch(entry, &tap.selector_id, &Input::Tap, door) {
                Then::Nothing if sends => Then::Rebuild,
                then => then,
            }
        }
        Some(E::Dismissed(_)) => dismiss(entry, door),
        Some(E::Change(change)) => {
            if entry.handlers.get(&change.selector_id).is_none()
                && let Some(outcome) = super::inline::stale_text(&mut entry.ui, change)
            {
                take_outcome(entry, outcome, door);
                return Then::Rebuild;
            }
            let input = match &change.value {
                Some(wire::room_change::Value::Text(text)) => Input::Text(text.clone()),
                Some(wire::room_change::Value::Integer(n)) => Input::Integer(*n),
                Some(wire::room_change::Value::Flag(flag)) => Input::Flag(*flag),
                Some(wire::room_change::Value::Option(option)) => Input::Option(option.clone()),
                Some(wire::room_change::Value::Moment(moment)) => Input::Moment(moment.clone()),
                None => return Then::Nothing,
            };
            let name = match entry.handlers.get(&change.selector_id) {
                Some(Handler::Field(name)) => Some(name.clone()),
                Some(Handler::SearchTerm) => Some(SEARCH_FIELD.to_owned()),
                _ => None,
            };
            if let (Input::Text(text), Some(name)) = (&input, name)
                && entry.ui.fields.change(&name, change.seq, text) == super::field::Taken::Stale
            {
                return Then::Nothing;
            }
            dispatch(entry, &change.selector_id, &input, door)
        }
        Some(E::Canvas(canvas)) => match &canvas.kind {
            Some(kind) => dispatch(
                entry,
                &canvas.selector_id,
                &Input::Canvas(kind.clone()),
                door,
            ),
            None => Then::Nothing,
        },
        Some(E::Minute(_)) | None => Then::Nothing,
    }
}

fn explicit_save(blocks: &[wire::RoomBlock]) -> Option<&wire::RoomExplicitSave> {
    blocks.iter().find_map(|block| match &block.kind {
        Some(wire::room_block::Kind::Form(wire::RoomForm {
            save: Some(wire::room_form::Save::Explicit(save)),
            ..
        })) => Some(save),
        Some(wire::room_block::Kind::Section(section)) => explicit_save(&section.blocks),
        _ => None,
    })
}

fn form_save(entry: &Entry) -> Option<&wire::RoomExplicitSave> {
    match entry.last.as_ref()?.state.as_ref()? {
        wire::room::State::Ready(ready) => explicit_save(&ready.blocks),
        _ => None,
    }
}

/// Whether a tap on `selector` would lose edits. Back from a new item leaves its draft, so only
/// Cancel, which throws that away, asks.
fn leaves_edits(entry: &Entry, selector: &str, door: &dyn Door) -> bool {
    let back = entry.handlers.get(selector) == Some(&Handler::Back);
    form_save(entry).map_or_else(
        || back && entry.screen.unsaved(&entry.ui),
        |save| {
            save.dirty
                && (save.cancel_selector_id == selector
                    || (back && !draft_held(door, &entry.screen.key())))
        },
    )
}

fn ask_to_discard(entry: &mut Entry) -> Then {
    entry.asking = form_save(entry)
        .and_then(|save| entry.handlers.get(&save.cancel_selector_id))
        .cloned()
        .or_else(|| entry.screen.unsaved(&entry.ui).then_some(Handler::Back))
        .map(Asking::Discard);
    Then::Rebuild
}

fn dismiss(entry: &mut Entry, door: &dyn Door) -> Then {
    if entry.asking.take().is_some() {
        return Then::Rebuild;
    }
    if let Some(cancel) = entry.last.as_ref().and_then(confirm_cancel) {
        return dispatch(entry, &cancel, &Input::Tap, door);
    }
    let Some((cancel, dirty)) =
        form_save(entry).map(|save| (save.cancel_selector_id.clone(), save.dirty))
    else {
        return if entry.screen.unsaved(&entry.ui) {
            ask_to_discard(entry)
        } else {
            Then::Go(Nav::Pop)
        };
    };
    if draft_held(door, &entry.screen.key()) {
        Then::Go(Nav::Pop)
    } else if dirty {
        ask_to_discard(entry)
    } else {
        dispatch(entry, &cancel, &Input::Tap, door)
    }
}

fn draft_held(door: &dyn Door, key: &str) -> bool {
    let vault = door.vault_id();
    RESUMABLE_DRAFTS.iter().any(|(kind, base)| {
        let route = if *kind == "checkpoint" {
            key.starts_with(base) && key.ends_with("/checkpoint")
        } else {
            key.strip_prefix(base)
                .is_some_and(|tail| tail.is_empty() || tail.starts_with('/'))
        };
        route && door.device_get(&format!("draft.{vault}.{kind}")).is_some()
    })
}

fn question(key: &str, asking: &Asking) -> Result<(wire::Room, HandlerMap), RoomError> {
    use crate::strings::shared;
    let locale = crate::strings::Locale::En;
    let mut sel = super::selector::Sel::new();
    let keep = Handler::Tag("system:keep".to_owned());
    let (name, title, confirm) = match asking {
        Asking::Discard(leave) => (
            "discard",
            shared::discard_title(locale),
            super::blocks::Confirm {
                class: wire::RoomConfirmClass::Outlined,
                title: &shared::discard_title(locale),
                body: &if *leave == Handler::Back {
                    shared::discard_words_body(locale)
                } else {
                    shared::discard_body(locale)
                },
                warning: "",
                confirm_label: &shared::discard_confirm(locale),
                confirm: Handler::Tag("system:discard".to_owned()),
                cancel_label: &shared::discard_keep(locale),
                cancel: keep,
            },
        ),
        Asking::Sure(sure) => (
            "sure",
            sure.title.clone(),
            super::blocks::Confirm {
                class: wire::RoomConfirmClass::Unspecified,
                title: &sure.title,
                body: &sure.body,
                warning: "",
                confirm_label: &shared::odd_change(locale),
                confirm: keep,
                cancel_label: &shared::odd_anyway(locale),
                cancel: Handler::Tag("system:anyway".to_owned()),
            },
        ),
    };
    let confirm = super::blocks::confirm(&mut sel, confirm);
    let room = super::frame::room(wire::RoomKind::Sheet, &format!("{key}/{name}"))
        .title(&title)
        .ready(vec![confirm])
        .build();
    Ok((room, sel.finish()?))
}

/// Some detail pages put the title on the page itself and leave the bar empty.
/// Only use the page heading, never a secondary card or a Locker item.
fn canvas_title(room: &wire::Room) -> Option<String> {
    if room.key.starts_with("locker") {
        return None;
    }
    let wire::room::State::Ready(ready) = room.state.as_ref()? else {
        return None;
    };
    ready.blocks.iter().find_map(|block| match &block.kind {
        Some(wire::room_block::Kind::NoteEditor(editor)) => Some(super::notes::note_display_title(
            &editor.title,
            &editor.body,
        )),
        Some(wire::room_block::Kind::Hero(hero))
            if hero.leading && !hero.title.trim().is_empty() =>
        {
            Some(hero.title.trim().to_owned())
        }
        _ => None,
    })
}

fn confirm_cancel(room: &wire::Room) -> Option<String> {
    let wire::room::State::Ready(ready) = room.state.as_ref()? else {
        return None;
    };
    ready.blocks.iter().find_map(|block| match &block.kind {
        Some(wire::room_block::Kind::Confirm(confirm)) => Some(confirm.cancel_selector_id.clone()),
        _ => None,
    })
}

fn is_owner_prompt(tag: &str) -> bool {
    tag == "locker:unlock"
        || tag == super::locker_import::UNLOCK
        || tag == super::fill::UNLOCK
        || tag.starts_with("locker:history-reveal:")
        || tag.starts_with("chat:reveal:")
}

fn clear_chat_entry(entry: &mut Entry, door: Option<&dyn Door>) {
    if !entry.screen.key().starts_with("chat/") {
        return;
    }
    if let Some(door) = door {
        for tag in entry.pending.values() {
            super::export::cleanup_pending(door, tag);
        }
    }
    cancel_owner_prompts_into_outbox(entry);
    entry.screen.clear_ephemeral();
    scrub_secret_snapshot(entry);
    entry.deferred_effect_results.clear();
}

fn clear_locker_entry(entry: &mut Entry, door: Option<&dyn Door>) {
    if !entry.screen.key().starts_with("locker") {
        return;
    }
    if let Some(door) = door {
        for tag in entry.pending.values() {
            super::export::cleanup_pending(door, tag);
        }
    }
    cancel_owner_prompts_into_outbox(entry);
    entry.asking = None;
    entry.screen.clear_ephemeral();
    scrub_locker_snapshot(entry);
    entry.deferred_effect_results.clear();
}

fn cancel_owner_prompts_into_outbox(entry: &mut Entry) {
    let cancel = cancel_owner_prompts(entry);
    entry.outbox.extend(cancel);
}

fn cancel_owner_prompts(entry: &mut Entry) -> Vec<wire::ShellEffect> {
    let ids: Vec<u64> = entry
        .pending
        .iter()
        .filter_map(|(id, tag)| is_owner_prompt(tag).then_some(*id))
        .collect();
    for id in &ids {
        entry.pending.remove(id);
    }
    entry
        .deferred_effect_results
        .retain(|result| !ids.contains(&result.effect_id));
    entry
        .outbox
        .retain(|effect| !ids.contains(&effect.effect_id));
    ids.into_iter()
        .map(|_| {
            entry.asked += 1;
            wire::ShellEffect {
                effect_id: (entry.id << 32) | entry.asked,
                kind: Some(wire::shell_effect::Kind::OwnerCheck(
                    wire::ShellOwnerCheck {
                        cancel: true,
                        ..wire::ShellOwnerCheck::default()
                    },
                )),
            }
        })
        .collect()
}

fn scrub_locker_snapshot(entry: &mut Entry) {
    if !entry.screen.key().starts_with("locker") {
        return;
    }
    let Some(room) = entry.last.as_mut() else {
        return;
    };
    room.secure = true;
    let Some(wire::room::State::Ready(ready)) = room.state.as_mut() else {
        return;
    };
    for block in &mut ready.blocks {
        scrub_secret_block(block);
    }
}

fn scrub_secret_snapshot(entry: &mut Entry) {
    let Some(room) = entry.last.as_mut() else {
        return;
    };
    room.secure = false;
    let Some(wire::room::State::Ready(ready)) = room.state.as_mut() else {
        return;
    };
    for block in &mut ready.blocks {
        scrub_secret_block(block);
    }
}

fn scrub_secret_block(block: &mut wire::RoomBlock) {
    match block.kind.as_mut() {
        Some(wire::room_block::Kind::Facts(facts)) => {
            for fact in &mut facts.facts {
                if fact.kind == wire::RoomFactKind::Secret as i32 {
                    fact.value.zeroize();
                    fact.sealed = true;
                }
            }
        }
        Some(wire::room_block::Kind::Section(section)) => {
            for nested in &mut section.blocks {
                scrub_secret_block(nested);
            }
        }
        Some(wire::room_block::Kind::Form(form)) => {
            let rows = form.repeats.iter_mut().flat_map(|repeat| &mut repeat.rows);
            for field in form
                .fields
                .iter_mut()
                .chain(rows.flat_map(|row| &mut row.fields))
            {
                if let Some(wire::room_field::Input::Secret(secret)) = field.input.as_mut() {
                    secret.value.zeroize();
                }
            }
        }
        _ => {}
    }
}

fn selection_limit() -> Status {
    Status {
        sentence: super::super::strings::shared::selection_limit(super::super::strings::Locale::En),
        undo: false,
        refused: true,
        seq: 0,
    }
}

fn dispatch(entry: &mut Entry, selector: &str, input: &Input, door: &dyn Door) -> Then {
    let Some(handler) = entry.handlers.get(selector).cloned() else {
        if matches!(input, Input::Moment(_)) && entry.screen.stale_moment(selector) {
            entry.status = Outcome::refuse(&crate::strings::shared::write_refused(
                crate::strings::Locale::En,
            ))
            .status;
            return Then::Rebuild;
        }
        return Then::Nothing;
    };
    if let Handler::NextPage(section) = &handler {
        return next_page(entry, selector, section, input, door);
    }
    let undo_allowed = entry.status.as_ref().is_some_and(|status| status.undo)
        && entry.status_undo_generation == Some(door.undo_generation());
    let undo_creation =
        undo_allowed && entry.pop_on_undo_generation == entry.status_undo_generation;
    entry.status = None;
    entry.status_undo_generation = None;
    match handler {
        Handler::Act(act) => match door.act(&act) {
            Ok(done) => {
                // The picked records have left the list.
                if act.name == "entity.trash" {
                    entry.ui.select_mode(false);
                }
                let supersedes_undo = done.supersedes_undo;
                if supersedes_undo {
                    entry.status = Some(Status {
                        sentence: done.sentence,
                        undo: done.undo,
                        refused: false,
                        seq: 0,
                    });
                    entry.status_undo_generation = None;
                } else if !undo_allowed {
                    entry.status = Some(Status {
                        sentence: done.sentence,
                        undo: false,
                        refused: false,
                        seq: 0,
                    });
                    entry.status_undo_generation = None;
                }
                if let Some(key) = &act.replace {
                    Then::Go(Nav::Replace(key.clone()))
                } else if act.back {
                    Then::Go(Nav::Pop)
                } else if supersedes_undo {
                    Then::RebuildAfterCommit
                } else {
                    Then::Rebuild
                }
            }
            Err(refused) => {
                entry.status = Some(Status {
                    sentence: refused.0,
                    undo: false,
                    refused: true,
                    seq: 0,
                });
                Then::Rebuild
            }
        },
        Handler::Offer => {
            let offer = entry.offer.take().filter(|_| undo_allowed);
            let outcome = match offer {
                Some((_, offer)) => match door.extend_undo(&offer.acts) {
                    Ok(undo) => Outcome::done(&offer.done, undo),
                    Err(refused) => Outcome::refuse(&refused.0),
                },
                None => Outcome::refuse(&crate::strings::room::act_refused(
                    crate::strings::Locale::En,
                )),
            };
            entry.status = outcome.status;
            Then::RebuildAfterCommit
        }
        Handler::Undo => {
            entry.status = None;
            entry.status_undo_generation = None;
            entry.status = Some(
                match if undo_allowed {
                    door.undo()
                } else {
                    Err(crate::room::door::Refused(
                        crate::strings::room::act_refused(crate::strings::Locale::En),
                    ))
                } {
                    Ok(done) => Status {
                        sentence: done.sentence,
                        undo: false,
                        refused: false,
                        seq: 0,
                    },
                    Err(refused) => Status {
                        sentence: refused.0,
                        undo: undo_allowed,
                        refused: true,
                        seq: 0,
                    },
                },
            );
            entry.screen.invalidate_reads();
            if undo_creation && entry.status.as_ref().is_some_and(|status| !status.refused) {
                Then::Go(Nav::Pop)
            } else {
                Then::Rebuild
            }
        }
        Handler::Open(key) => Then::Go(Nav::Push(key)),
        Handler::OpenSearchResult(key) => {
            entry.ui.search_private |= key.split('/').next() == Some(super::locker::LOCKER);
            let _ = super::search_view::remember(door, &entry.ui);
            if key.starts_with("chat/") && entry.screen.key().starts_with(super::chat::THREADS) {
                Then::Go(Nav::Replace(key))
            } else {
                Then::Go(Nav::Push(key))
            }
        }
        Handler::Ask(_) if entry.ui.search_private => Then::Nothing,
        Handler::Ask(question) => Then::Go(Nav::Ask(question)),
        Handler::Back => Then::Go(Nav::Pop),
        Handler::Pick(id) => {
            entry.status = entry.ui.pick(&id).then(selection_limit);
            Then::Rebuild
        }
        Handler::SelectMode(on) => {
            entry.ui.select_mode(on);
            Then::Rebuild
        }
        Handler::SelectPhotos { start } => {
            let Input::Canvas(wire::room_canvas_event::Kind::PhotoRun(run)) = input else {
                return Then::Nothing;
            };
            if start {
                if !run.picked
                    || entry.ui.selecting()
                    || !run.photo_ids.iter().any(|id| entry.ui.listed_here(id))
                {
                    return Then::Nothing;
                }
                entry.ui.select_mode(true);
            }
            let full = run
                .photo_ids
                .iter()
                .any(|id| entry.ui.set_picked(id, run.picked));
            entry.status = full.then(selection_limit);
            Then::Rebuild
        }
        Handler::SelectWith(id) => {
            entry.ui.select_mode(true);
            entry.status = entry.ui.pick(&id).then(selection_limit);
            Then::Rebuild
        }
        Handler::SelectAll => {
            entry.status = entry.ui.pick_all().then(selection_limit);
            Then::Rebuild
        }
        Handler::SearchOpen => {
            entry.ui.open_search();
            Then::Rebuild
        }
        Handler::SearchClose => {
            door.search_cancel(entry.ui.search_channel);
            entry.ui.close_search();
            Then::Rebuild
        }
        Handler::SearchTerm => {
            if let Input::Text(term) = input {
                if term.is_empty() {
                    door.search_cancel(entry.ui.search_channel);
                }
                entry.ui.set_term(term);
            }
            Then::Rebuild
        }
        Handler::Filter(id) => {
            entry.ui.toggle_filter(&id);
            Then::Rebuild
        }
        Handler::FilterClear => {
            entry.ui.clear_filters();
            Then::Rebuild
        }
        Handler::Lens(lens) => {
            entry.ui.set_lens(&lens);
            Then::Rebuild
        }
        Handler::ClearKept(tag) => {
            entry.ui.clear_filters();
            own(entry, &tag, input, door)
        }
        Handler::Field(name) => own(entry, &name, input, door),
        Handler::Tag(tag) if tag == "search:clear-recent" => {
            if let Err(sentence) = super::search_view::clear_recent(door) {
                entry.status = Some(Status {
                    sentence,
                    undo: false,
                    refused: true,
                    seq: 0,
                });
            }
            Then::Rebuild
        }
        Handler::RecentSearch(term) => {
            entry.ui.set_term(&term);
            Then::Rebuild
        }
        Handler::SearchApp(app) => {
            entry.ui.search_private |= app == super::locker::LOCKER;
            let term = centraid_search::runner::home_scope(entry.ui.search_term())
                .filter(|(scoped, _)| *scoped == app && entry.ui.search_scope == app)
                .map_or_else(|| entry.ui.search_term().to_owned(), |(_, term)| term);
            let route = if app == "chat" {
                super::chat::THREADS.to_owned()
            } else {
                app
            };
            Then::PushSearch {
                route,
                term,
                private: entry.ui.search_private,
            }
        }
        Handler::Tag(tag) if tag == "retry" && entry.ui.search_open() => {
            door.search_cancel(entry.ui.search_channel);
            entry.ui.restart_search();
            own(entry, &tag, input, door)
        }
        Handler::Tag(tag) if tag == "system:read-retry" => Then::Rebuild,
        Handler::Tag(tag) if tag == "system:keep" => {
            entry.asking = None;
            Then::Rebuild
        }
        Handler::Tag(tag) if tag == "system:discard" => match entry.asking.take() {
            Some(Asking::Discard(Handler::Tag(cancel))) => own(entry, &cancel, input, door),
            _ => {
                entry.screen.discarded(door);
                Then::Go(Nav::Pop)
            }
        },
        Handler::Tag(tag) if tag == "system:anyway" => match entry.asking.take() {
            Some(Asking::Sure(sure)) => own(entry, &sure.anyway, input, door),
            _ => Then::Rebuild,
        },
        Handler::Tag(tag) => own(entry, &tag, input, door),
        Handler::NextPage(section) => next_page(entry, selector, &section, input, door),
    }
}

/// The shell asks by itself, so a status line stays where it is.
fn next_page(
    entry: &mut Entry,
    selector: &str,
    section: &str,
    input: &Input,
    door: &dyn Door,
) -> Then {
    entry.turning = Some(selector.to_owned());
    if entry.unread.take().as_deref() == Some(selector) {
        return Then::Rebuild;
    }
    let turn = entry.ui.page_turns.entry(section.to_owned()).or_default();
    *turn = turn.wrapping_add(1);
    if is_search_section(section) {
        entry.ui.advance_search_page();
        return Then::Rebuild;
    }
    own(entry, &format!("next:{section}"), input, door)
}

/// Say under the rows already shown that the page `asked` picks out could not be read.
fn say_unread(blocks: &mut [wire::RoomBlock], asked: &impl Fn(&str) -> bool) {
    use wire::room_block::Kind as B;
    for block in blocks {
        let (selector, failed) = match block.kind.as_mut() {
            Some(B::Section(section)) => {
                say_unread(&mut section.blocks, asked);
                (
                    &section.next_page_selector_id,
                    &mut section.next_page_failed,
                )
            }
            Some(B::Trash(trash)) => (&trash.next_page_selector_id, &mut trash.next_page_failed),
            Some(B::PhotoGrid(grid)) => (&grid.next_page_selector_id, &mut grid.next_page_failed),
            _ => continue,
        };
        if asked(selector) {
            *failed = crate::strings::shared::next_page_failed(crate::strings::Locale::En);
        }
    }
}

fn is_search_section(section: &str) -> bool {
    section.starts_with("search/section/")
}

fn own(entry: &mut Entry, tag: &str, input: &Input, door: &dyn Door) -> Then {
    let initial = entry.ui.inline.initial_revision();
    let outcome: Outcome = {
        let mut event = Event {
            ui: &mut entry.ui,
            door,
        };
        super::inline::on(&mut event, tag, input)
            .or_else(|| super::location::check_result(&event, tag, input))
            .or_else(|| super::follow::handle(&mut event, tag))
            .or_else(|| super::attachments::handle_preview(&event, tag, input))
            .or_else(|| super::item_menu::handle(&mut event, tag))
            .or_else(|| super::export::handle(&mut event, tag, input))
            .unwrap_or_else(|| entry.screen.on(&mut event, tag, input))
    };
    if !outcome.status.as_ref().is_some_and(|status| status.refused) {
        remember_inline(entry, initial);
    }
    match take_outcome(entry, outcome, door) {
        Nav::Stay => Then::Rebuild,
        Nav::Sure(sure) => {
            entry.asking = Some(Asking::Sure(sure));
            Then::Rebuild
        }
        other => Then::Go(other),
    }
}

fn take_outcome(entry: &mut Entry, outcome: Outcome, door: &dyn Door) -> Nav {
    if let Some(status) = outcome.status {
        entry.status = Some(status);
    }
    if let Some(offer) = outcome.offer {
        entry.offer = Some((door.undo_generation(), offer));
    }
    if let Some((tag, kind)) = outcome.effect {
        entry.asked += 1;
        let effect_id = (entry.id << 32) | entry.asked;
        entry.pending.insert(effect_id, tag);
        entry.outbox.push(wire::ShellEffect {
            effect_id,
            kind: Some(kind),
        });
    }
    outcome.nav
}

fn rebuild(entry: &mut Entry, door: &dyn Door) -> Result<(), Refusal> {
    let turning = entry.turning.take();
    if entry.status.as_ref().is_some_and(|status| status.undo)
        && entry.status_undo_generation != Some(door.undo_generation())
    {
        if let Some(status) = entry.status.as_mut() {
            status.undo = false;
        }
        entry.status_undo_generation = None;
    }
    if let Some(asking) = &entry.asking {
        let (mut room, handlers) = question(&entry.screen.key(), asking)?;
        room.hue_key.clone_from(&entry.hue_key);
        entry.handlers = handlers;
        entry.last = Some(room);
        entry.clocks.clear();
        return Ok(());
    }
    let mut build = Build::new(&mut entry.ui, door, entry.depth);
    build.parent.clone_from(&entry.parent);
    build.parent_key.clone_from(&entry.parent_key);
    let mut room = entry.screen.build(&mut build);
    if room.hue_key.is_empty() {
        room.hue_key.clone_from(&entry.hue_key);
    }
    let Parts {
        mut sel,
        reads,
        mut watched,
        read_failed,
        clocks,
    } = build.into_parts();
    super::selecting::dress(&mut room, &sel, &entry.ui);
    // No vault is in front yet, so a read that failed has not been answered: the room loads until the
    // shelf says one is, and is then built again.
    let opening = door.opening();
    entry.before_vault = opening;
    if opening {
        watched.insert(centraid_core::vaults::SHELF_TABLE);
    }
    if !read_failed
        && matches!(room.state, Some(wire::room::State::Ready(_)))
        && let Some(search) = room.search.as_mut().filter(|search| search.open)
    {
        super::search_view::decorate(&mut sel, search, &entry.ui, door, &room.key);
        super::search_view::say_state(room.header.get_or_insert_default(), &entry.ui);
    }
    if super::avatars::fill(&mut room, door) {
        watched.insert("person");
    }
    if entry.ui.search_open()
        && !entry.ui.search_term().trim().is_empty()
        && (entry.ui.search_pending
            || entry.ui.search_indexing
            || !entry.ui.search_hits().is_empty())
        && let Some(wire::room::State::Ready(ready)) = room.state.as_mut()
    {
        ready
            .blocks
            .retain(|block| !matches!(block.kind, Some(wire::room_block::Kind::Empty(_))));
    }
    let preserve_status_on_read_failure =
        std::mem::take(&mut entry.preserve_status_on_read_failure);
    entry.unread = None;
    if let Some(asked) = turning
        && !opening
        && (read_failed || matches!(room.state, Some(wire::room::State::Failed(_))))
        && let Some(wire::room::State::Ready(ready)) =
            entry.last.as_mut().and_then(|last| last.state.as_mut())
    {
        say_unread(&mut ready.blocks, &|selector| selector == asked);
        entry.unread = Some(asked);
        return Ok(());
    }
    if read_failed {
        if !preserve_status_on_read_failure {
            entry.status = None;
        }
        let more: std::collections::BTreeSet<String> = room
            .band
            .iter()
            .filter_map(|band| band.more.as_ref())
            .flat_map(|menu| &menu.sections)
            .flat_map(|section| &section.items)
            .map(|item| item.selector_id.clone())
            .collect();
        sel.fail_closed(&more);
        if let Some(header) = room.header.as_mut() {
            header.keys.retain(|key| sel.handles(&key.selector_id));
            header.filter = None;
            if let Some(lockup) = header.lockup.as_mut() {
                lockup.landed_selector_id.clear();
                if !sel.handles(&lockup.courtyard_selector_id) {
                    lockup.courtyard_selector_id.clear();
                }
            }
        }
        if let Some(search) = room.search.as_mut() {
            search.recent.clear();
            search.containers.clear();
            search.ask = None;
        }
        let sentence = super::unread::sentence(
            &room.key,
            &crate::strings::shared::read_failed(crate::strings::Locale::En),
        );
        room.state = Some(if opening {
            wire::room::State::Loading(wire::RoomLoading::default())
        } else {
            wire::room::State::Failed(wire::RoomFailed {
                sentence,
                retry_label: crate::strings::shared::kit_retry(crate::strings::Locale::En),
                retry_selector_id: sel.on(
                    "system/read-retry",
                    Handler::Tag("system:read-retry".to_owned()),
                ),
            })
        });
    }
    if entry.ui.search_open()
        && room.search.is_none()
        && matches!(room.state, Some(wire::room::State::Failed(_)))
        && let Some(drawn) = entry.last.as_ref().and_then(|last| last.search.as_ref())
    {
        room.search = Some(wire::RoomSearch {
            scope_label: drawn.scope_label.clone(),
            ..super::frame::search_slot(&mut sel, &entry.ui, &drawn.placeholder)
        });
    }
    let turned_into_a_question = room.kind() == wire::RoomKind::Sheet
        && entry
            .last
            .as_ref()
            .is_some_and(|last| last.kind() != wire::RoomKind::Sheet);
    if turned_into_a_question
        && entry
            .status
            .as_ref()
            .is_some_and(|status| status.seq != 0 && !status.refused)
    {
        entry.status = None;
    }
    if let Some(status) = entry.status.as_mut()
        && status.seq == 0
    {
        status.seq = next_status_seq();
    }
    if let Some(status) = entry
        .status
        .as_ref()
        .filter(|status| status.refused || !entry.screen.quiet_status())
    {
        room.status_line = Some(wire::RoomStatusLine {
            sentence: status.sentence.clone(),
            seq: status.seq,
            action_label: String::new(),
            action_selector_id: String::new(),
            refused: status.refused,
            kind: if status.refused {
                wire::StatusKind::Unspecified.into()
            } else {
                wire::StatusKind::Done.into()
            },
        });
        if status.undo {
            let offer = entry
                .offer
                .as_ref()
                .filter(|(at, _)| Some(*at) == entry.status_undo_generation);
            let (id, label) = match offer {
                Some((_, offer)) => (sel.on("status/offer", Handler::Offer), offer.label.clone()),
                None => (
                    sel.on("status/undo", Handler::Undo),
                    crate::strings::shared::undo_label(crate::strings::Locale::En),
                ),
            };
            if let Some(line) = room.status_line.as_mut() {
                line.action_label = label;
                line.action_selector_id = id;
            }
        }
    }
    let mut handlers = sel.finish()?;
    if entry.ui.search_page_failed
        && let Some(wire::room::State::Ready(ready)) = room.state.as_mut()
    {
        say_unread(
            &mut ready.blocks,
            &|selector| matches!(handlers.get(selector), Some(Handler::NextPage(section)) if is_search_section(section)),
        );
    }
    keep_a_way_out(&mut room, &mut handlers);
    if room.kind() == wire::RoomKind::PushedPage
        && !entry.over_own_root
        && let Some(parent) = entry.parent.as_deref()
        && let Some(back) = room.header.as_mut().and_then(|header| header.back.as_mut())
        && handlers.get(&back.selector_id) == Some(&Handler::Back)
    {
        back.shown = super::frame::back_shown(parent);
        parent.clone_into(&mut back.label);
    }
    let loading = matches!(room.state, Some(wire::room::State::Loading(_)));
    if loading && opening && entry.last.is_some() {
        return Ok(());
    }
    if !loading && let Some(place) = entry.restore.take() {
        room.restore = Some(place.wire());
    }
    entry.handlers = handlers;
    entry.reads = reads;
    entry.watched = watched;
    room.tells_time = !clocks.is_empty();
    entry.last = Some(room);
    entry.clocks = clocks;
    Ok(())
}

fn keep_a_way_out(room: &mut wire::Room, handlers: &mut HandlerMap) {
    let failed = matches!(room.state, Some(wire::room::State::Failed(_)));
    let blocks = match &room.state {
        Some(wire::room::State::Ready(ready)) => ready.blocks.as_slice(),
        _ => &[],
    };
    let wanted = match room.kind() {
        wire::RoomKind::Editor => failed,
        wire::RoomKind::Sheet => {
            !is_short_choice(blocks)
                && explicit_save(blocks).is_none_or(|save| save.cancel_selector_id.is_empty())
        }
        _ => false,
    };
    if !wanted {
        return;
    }
    let label = if failed {
        crate::strings::shared::kit_cancel(crate::strings::Locale::En)
    } else {
        crate::strings::shared::kit_dismiss(crate::strings::Locale::En)
    };
    let sheet = room.kind() == wire::RoomKind::Sheet;
    let header = room.header.get_or_insert_with(wire::RoomHeader::default);
    let given = header
        .back
        .as_ref()
        .filter(|back| handlers.get(&back.selector_id).is_some());
    let selector_id = match given {
        Some(back) if !sheet || handlers.get(&back.selector_id) != Some(&Handler::Back) => return,
        Some(back) => back.selector_id.clone(),
        None => handlers.way_out(),
    };
    header.back = Some(wire::RoomBack {
        selector_id,
        shown: super::frame::back_shown(&label),
        label,
    });
}

/// A menu or a question: a swipe or its own Cancel closes it, so it has no close key.
fn is_short_choice(blocks: &[wire::RoomBlock]) -> bool {
    use wire::room_block::Kind as K;
    !blocks.is_empty()
        && blocks.iter().all(|block| {
            matches!(
                block.kind,
                Some(K::Confirm(_) | K::Menu(_) | K::Hero(_) | K::Prose(_) | K::Actions(_))
            )
        })
}

/// The app hue is explicit Rust room authority, resolved from registered route families.
/// Generic child pages have no match and inherit the hue captured from their caller on open.
fn app_hue_for_room_key(key: &str) -> Option<&'static str> {
    let route = key.split('/').next()?;
    match route {
        "people" | "person" => Some("people"),
        "money" => Some("money"),
        "photos" | "photo" => Some("photos"),
        "locker" | "fill" => Some("locker"),
        "docs" => Some("docs"),
        "calendar" => Some("calendar"),
        "reminders" => Some("reminders"),
        "notes" => Some("notes"),
        "health" => Some("health"),
        _ => None,
    }
}

fn hue_key_for_room(key: &str, inherited: &str) -> String {
    app_hue_for_room_key(key).unwrap_or(inherited).to_owned()
}

static STATUS_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The next status-line sequence number: it only rises, so a view can tell two lines with the same
/// words apart.
pub(crate) fn next_status_seq() -> u64 {
    STATUS_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1
}

#[cfg(test)]
mod hue_tests {
    use super::{Rooms, hue_key_for_room};
    use crate::room::{
        Build, Done, Door, Event, Input, Outcome, Refused, Registry, RoomScreen, Status,
        selector::{Act, Handler},
    };
    use centraid_api_proto::core_v1 as wire;

    struct EffectRoom {
        child: bool,
        push_after_result: bool,
    }

    impl RoomScreen for EffectRoom {
        fn key(&self) -> String {
            if self.child { "child" } else { "effect" }.to_owned()
        }

        fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
            if self.child {
                b.sel.on("back", Handler::Back);
            } else {
                b.sel.on("ask", Handler::Tag("ask".to_owned()));
            }
            wire::Room::default()
        }

        fn on(&mut self, _: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
            match (tag, input) {
                ("ask", Input::Tap) => Outcome::effect(
                    "picked",
                    wire::shell_effect::Kind::PickFile(wire::ShellPickFile::default()),
                ),
                ("picked", Input::Effect(_)) if self.push_after_result => Outcome::push("child"),
                ("picked", Input::Effect(_)) => Outcome {
                    status: Some(Status {
                        sentence: "effect completed".to_owned(),
                        undo: false,
                        refused: false,
                        seq: 0,
                    }),
                    ..Outcome::default()
                },
                _ => Outcome::default(),
            }
        }
    }

    struct SwapRoom;

    impl RoomScreen for SwapRoom {
        fn key(&self) -> String {
            "swapper".to_owned()
        }

        fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
            b.sel.on("swap", Handler::Tag("swap".to_owned()));
            wire::Room::default()
        }

        fn on(&mut self, _: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
            if tag == "swap" {
                Outcome::swap("child")
            } else {
                Outcome::default()
            }
        }
    }

    /// A search worker the test moves by hand: a run is answered only once it is finished.
    #[derive(Default)]
    struct TestDoor {
        runs: std::cell::RefCell<std::collections::BTreeMap<u64, u64>>,
        finished: std::cell::RefCell<std::collections::BTreeMap<u64, u64>>,
    }

    impl TestDoor {
        fn finish(&self, channel: u64) -> String {
            let run = self.runs.borrow()[&channel];
            self.finished.borrow_mut().insert(channel, run);
            format!("search_complete:{channel}")
        }

        fn runs(&self, channel: u64) -> u64 {
            self.runs.borrow()[&channel]
        }
    }

    impl Door for TestDoor {
        fn search_ready(&self, channel: u64) -> bool {
            self.runs.borrow().get(&channel) == self.finished.borrow().get(&channel)
        }

        fn undo_generation(&self) -> u64 {
            0
        }

        fn act(&self, _: &Act) -> Result<Done, Refused> {
            unreachable!()
        }

        fn undo(&self) -> Result<Done, Refused> {
            unreachable!()
        }

        fn now_ms(&self) -> i64 {
            0
        }

        fn search_latest(
            &self,
            job: &centraid_search::runner::Job,
        ) -> Option<centraid_search::runner::Status> {
            self.runs.borrow_mut().insert(job.channel, job.run);
            if self.finished.borrow().get(&job.channel) != Some(&job.run) {
                return Some(centraid_search::runner::Status::Pending);
            }
            Some(centraid_search::runner::Status::Ready(Ok(
                centraid_search::runner::Batch {
                    page: centraid_search::Page {
                        rows: vec![centraid_search::Target {
                            id: format!("found-{}", job.run),
                            entity: "photo".to_owned(),
                            title: "Lisbon".to_owned(),
                            ..Default::default()
                        }],
                        next: None,
                    },
                    corrected: String::new(),
                    indexing: false,
                    scope: String::new(),
                },
            )))
        }
    }

    struct PendingSearch;

    impl RoomScreen for PendingSearch {
        fn key(&self) -> String {
            "pending-search".to_owned()
        }

        fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
            b.ui.set_term("lisbon");
            crate::room::search_view::load(b.ui, b.door, &["photo"], "lisbon")
                .expect("the search is pending");
            crate::room::frame::room(wire::RoomKind::AppPlace, &self.key())
                .search(&mut b.sel, b.ui, "Search")
                .ready(crate::room::search_view::rows(b, false))
                .build()
        }
    }

    #[derive(Default)]
    struct PagedSearchDoor {
        jobs: std::cell::RefCell<Vec<Option<centraid_search::page::PageCursor>>>,
        failing: std::cell::Cell<bool>,
    }

    impl Door for PagedSearchDoor {
        fn undo_generation(&self) -> u64 {
            0
        }

        fn act(&self, _: &Act) -> Result<Done, Refused> {
            unreachable!()
        }

        fn undo(&self) -> Result<Done, Refused> {
            unreachable!()
        }

        fn now_ms(&self) -> i64 {
            0
        }

        fn search_latest(
            &self,
            job: &centraid_search::runner::Job,
        ) -> Option<centraid_search::runner::Status> {
            let after = job.request.page.after.clone();
            self.jobs.borrow_mut().push(after.clone());
            Some(centraid_search::runner::Status::Ready(
                if self.failing.get() {
                    Err("unreadable".to_owned())
                } else {
                    let page = if after.is_some() { "second" } else { "first" };
                    Ok(centraid_search::runner::Batch {
                        page: centraid_search::Page {
                            rows: vec![centraid_search::Target {
                                id: page.to_owned(),
                                entity: "photo".to_owned(),
                                title: page.to_owned(),
                                ..Default::default()
                            }],
                            next: after.is_none().then(|| centraid_search::page::PageCursor {
                                sort_key: "first".to_owned(),
                                pk: "first".to_owned(),
                            }),
                        },
                        corrected: String::new(),
                        indexing: false,
                        scope: String::new(),
                    })
                },
            ))
        }
    }

    struct PagedSearch;

    impl RoomScreen for PagedSearch {
        fn key(&self) -> String {
            "paged-search".to_owned()
        }

        fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
            b.ui.set_term("lisbon");
            let built = crate::room::frame::room(wire::RoomKind::AppPlace, &self.key());
            match crate::room::search_view::load(b.ui, b.door, &["photo"], "lisbon") {
                Ok(()) => {
                    let rows = crate::room::search_view::rows(b, false);
                    built.ready(rows).build()
                }
                Err(error) => built.failed(&mut b.sel, &error, "Try again").build(),
            }
        }
    }

    #[test]
    fn a_failed_page_of_results_keeps_the_first_and_is_read_again_on_a_tap() {
        let mut rooms = Rooms::new(Registry::new().exact("paged-search", || Box::new(PagedSearch)));
        let door = PagedSearchDoor::default();
        let mut shown = rooms
            .open(&door, "paged-search", "main", true)
            .expect("the first results");
        let results = |room: &wire::Room| match &room.state {
            Some(wire::room::State::Ready(ready)) => match ready.blocks[0].kind.as_ref() {
                Some(wire::room_block::Kind::Section(section)) => section.clone(),
                other => panic!("not a section: {other:?}"),
            },
            other => panic!("not ready: {other:?}"),
        };
        let mut ask = |shown: &super::Shown, door: &PagedSearchDoor| {
            let selector_id = results(&shown.room).next_page_selector_id;
            let event = wire::RoomEvent {
                kind: Some(wire::room_event::Kind::Tap(wire::RoomTap {
                    selector_id,
                    ..Default::default()
                })),
            };
            rooms
                .event(door, shown.instance, &event)
                .expect("the tap is taken")
                .expect("the room is shown")
        };

        door.failing.set(true);
        shown = ask(&shown, &door);
        let kept = results(&shown.room);
        assert_eq!(kept.blocks.len(), 1);
        assert_eq!(kept.next_page_failed, "Couldn’t load the rest. Try again.");
        assert_eq!(door.jobs.borrow().len(), 2, "no retry by itself");

        door.failing.set(false);
        shown = ask(&shown, &door);
        let all = results(&shown.room);
        assert_eq!(all.blocks.len(), 2);
        assert!(all.next_page_failed.is_empty() && all.next_page_selector_id.is_empty());
        let jobs = door.jobs.borrow();
        assert_eq!(jobs.len(), 3);
        assert_eq!(
            jobs[1], jobs[2],
            "the page that failed is the one read again"
        );
    }

    #[derive(Default)]
    struct UnreadableAtTimes {
        failing: std::cell::Cell<bool>,
    }

    impl Door for UnreadableAtTimes {
        fn undo_generation(&self) -> u64 {
            0
        }

        fn act(&self, _: &Act) -> Result<Done, Refused> {
            unreachable!()
        }

        fn undo(&self) -> Result<Done, Refused> {
            unreachable!()
        }

        fn now_ms(&self) -> i64 {
            i64::from(self.failing.get())
        }
    }

    struct Entries {
        says_it_failed: bool,
    }

    impl RoomScreen for Entries {
        fn key(&self) -> String {
            "entries".to_owned()
        }

        fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
            let room = crate::room::frame::room(wire::RoomKind::AppPlace, &self.key());
            if b.door.now_ms() == 0 {
                return room
                    .search(&mut b.sel, b.ui, "Search entries")
                    .ready(Vec::new())
                    .build();
            }
            if self.says_it_failed {
                return room
                    .failed(&mut b.sel, "Couldn’t load this.", "Try again")
                    .build();
            }
            assert!(b.reader().is_err());
            room.search(&mut b.sel, b.ui, "Search entries")
                .ready(Vec::new())
                .build()
        }
    }

    #[test]
    fn letters_typed_into_a_search_while_its_list_cannot_be_read_are_kept() {
        for says_it_failed in [false, true] {
            let mut rooms = Rooms::new(
                Registry::new().exact("entries", move || Box::new(Entries { says_it_failed })),
            );
            let door = UnreadableAtTimes::default();
            let opened = rooms.open(&door, "entries", "main", true).expect("open");
            let mut send = |kind| {
                rooms
                    .event(
                        &door,
                        opened.instance,
                        &wire::RoomEvent { kind: Some(kind) },
                    )
                    .expect("the event is taken")
                    .expect("the room is shown")
                    .room
            };
            let tap = |selector_id: String| {
                wire::room_event::Kind::Tap(wire::RoomTap {
                    selector_id,
                    ..Default::default()
                })
            };
            let field = |room: &wire::Room| room.search.clone().expect("the search stays");
            let search = field(&send(tap("search".to_owned())));
            let typed = |seq: u64, text: &str| {
                wire::room_event::Kind::Change(wire::RoomChange {
                    selector_id: search.selector_id.clone(),
                    seq,
                    value: Some(wire::room_change::Value::Text(text.to_owned())),
                })
            };
            send(typed(1, "cof"));

            door.failing.set(true);
            for (seq, text) in [(2, "cofe"), (3, "cofee")] {
                let room = send(typed(seq, text));
                assert!(matches!(room.state, Some(wire::room::State::Failed(_))));
                let shown = field(&room);
                assert!(shown.open && !shown.close_selector_id.is_empty());
                assert_eq!(shown.selector_id, search.selector_id);
                assert_eq!(shown.placeholder, "Search entries");
                assert_eq!((shown.term.as_str(), shown.accepted_seq), (text, seq));
            }

            door.failing.set(false);
            let room = send(typed(4, "coffee"));
            assert!(matches!(room.state, Some(wire::room::State::Ready(_))));
            let shown = field(&room);
            assert_eq!((shown.term.as_str(), shown.accepted_seq), ("coffee", 4));
        }
    }

    struct Dated;

    impl RoomScreen for Dated {
        fn key(&self) -> String {
            "dated".to_owned()
        }

        fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
            b.clock(|door, room| {
                if let Some(header) = room.header.as_mut() {
                    header.subtitle = format!("{} hours", door.now_ms() / 3_600_000);
                }
            });
            crate::room::frame::room(wire::RoomKind::AppPlace, &self.key())
                .subtitle(&format!("{} hours", b.door.now_ms() / 3_600_000))
                .ready(Vec::new())
                .build()
        }
    }

    struct Undated;

    impl RoomScreen for Undated {
        fn key(&self) -> String {
            "undated".to_owned()
        }

        fn build(&mut self, _: &mut Build<'_>) -> wire::Room {
            crate::room::frame::room(wire::RoomKind::AppPlace, &self.key())
                .ready(Vec::new())
                .build()
        }
    }

    #[derive(Default)]
    struct WallClock(std::cell::Cell<i64>);

    impl Door for WallClock {
        fn undo_generation(&self) -> u64 {
            0
        }

        fn act(&self, _: &Act) -> Result<Done, Refused> {
            unreachable!()
        }

        fn undo(&self) -> Result<Done, Refused> {
            unreachable!()
        }

        fn now_ms(&self) -> i64 {
            self.0.get()
        }
    }

    #[test]
    fn a_minute_moves_only_the_times_of_the_page_on_top_and_never_the_page() {
        let mut rooms = Rooms::new(
            Registry::new()
                .exact("dated", || Box::new(Dated))
                .exact("undated", || Box::new(Undated)),
        );
        let door = WallClock::default();
        let minute = wire::RoomEvent {
            kind: Some(wire::room_event::Kind::Minute(wire::RoomMinute {})),
        };
        let dated = rooms.open(&door, "dated", "main", true).expect("open");
        assert!(dated.room.tells_time);
        let entry = &mut rooms.stacks.get_mut("main").expect("a stack")[0];
        entry.last.as_mut().expect("drawn").restore = Some(wire::RoomPlace::default());

        door.0.set(3_600_000);
        let shown = rooms
            .event(&door, dated.instance, &minute)
            .expect("taken")
            .expect("the time moved");
        assert_eq!(shown.room.header.expect("a header").subtitle, "1 hours");
        assert_eq!(shown.room.restore, None, "the page stays where it is");
        assert!(
            rooms
                .event(&door, dated.instance, &minute)
                .expect("taken")
                .is_none()
        );

        let undated = rooms.open(&door, "undated", "main", false).expect("open");
        assert!(!undated.room.tells_time);
        door.0.set(7_200_000);
        for instance in [dated.instance, undated.instance] {
            assert!(
                rooms
                    .event(&door, instance, &minute)
                    .expect("taken")
                    .is_none()
            );
        }
    }

    struct Composer;

    impl RoomScreen for Composer {
        fn key(&self) -> String {
            "composer".to_owned()
        }

        fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
            b.ui.fields.get_or("question", "");
            b.sel.on("text", Handler::Field("question".to_owned()));
            b.sel.on("send", Handler::Tag("send".to_owned()));
            crate::room::frame::room(wire::RoomKind::AppPlace, &self.key())
                .ready(Vec::new())
                .build()
        }

        fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
            if tag == "send" && e.ui.fields.value("question") != Some("refused") {
                e.ui.fields.reset("question", "");
            }
            Outcome::default()
        }
    }

    #[test]
    fn a_send_is_counted_whether_the_words_were_taken_or_not() {
        for (words, left) in [("When is lunch?", ""), ("refused", "refused")] {
            let mut rooms = Rooms::new(Registry::new().exact("composer", || Box::new(Composer)));
            let door = TestDoor::default();
            let opened = rooms.open(&door, "composer", "main", true).expect("open");
            let mut send = |kind| {
                rooms
                    .event(
                        &door,
                        opened.instance,
                        &wire::RoomEvent { kind: Some(kind) },
                    )
                    .expect("the event is taken")
                    .expect("the room answers");
                let field = &rooms.stacks["main"][0].ui.fields;
                let field = field.get("question").expect("the field");
                (field.value().to_owned(), field.seq())
            };
            let typed = |seq, text: &str| {
                wire::room_event::Kind::Change(wire::RoomChange {
                    selector_id: "text".to_owned(),
                    seq,
                    value: Some(wire::room_change::Value::Text(text.to_owned())),
                })
            };
            assert_eq!(send(typed(1, words)), (words.to_owned(), 1));
            let sent = send(wire::room_event::Kind::Tap(wire::RoomTap {
                selector_id: "send".to_owned(),
                field_selector_id: "text".to_owned(),
                seq: 2,
            }));
            assert_eq!(sent, (left.to_owned(), 2));
            assert_eq!(send(typed(3, "And")), ("And".to_owned(), 3));
        }
    }

    #[test]
    fn a_private_prefill_keeps_the_app_search_field_open_during_loading() {
        let mut rooms =
            Rooms::new(Registry::new().exact("pending-search", || Box::new(PendingSearch)));
        let shown = rooms
            .open_with_term(
                &TestDoor::default(),
                "pending-search",
                "home",
                true,
                Some(("lisbon", true)),
                None,
            )
            .expect("the search opens");
        let field = shown.room.search.expect("the search field is available");
        assert!(field.open && !field.close_selector_id.is_empty());
        assert_eq!(field.term, "lisbon");
        assert!(field.ask.is_none());
    }

    #[test]
    fn a_completion_reaches_only_its_search_and_ignores_an_obsolete_notification() {
        let registry = Registry::new().exact("pending-search", || Box::new(PendingSearch));
        let mut rooms = Rooms::new(registry);
        let door = TestDoor::default();
        let first = rooms
            .open(&door, "pending-search", "first", true)
            .expect("first tab");
        let second = rooms
            .open(&door, "pending-search", "second", true)
            .expect("second tab");
        let a = rooms.stacks["first"][0].ui.search_channel;
        let b = rooms.stacks["second"][0].ui.search_channel;
        assert_ne!(a, b);
        door.finish(a);
        assert!(
            rooms
                .changed(&door, [&*format!("search_complete:{b}")])
                .is_empty()
        );
        let done = door.finish(b);
        let updated = rooms.changed(&door, [&*done]);
        assert_eq!(updated.len(), 1);
        assert_eq!(updated[0].instance, second.instance);
        assert!(updated[0].revision > second.revision && second.revision > first.revision);
        assert!(
            rooms.changed(&door, [&*done]).is_empty(),
            "the same results are not drawn twice"
        );
    }

    #[test]
    fn a_burst_of_writes_searches_once_more_and_keeps_the_results_until_then() {
        let mut rooms =
            Rooms::new(Registry::new().exact("pending-search", || Box::new(PendingSearch)));
        let door = TestDoor::default();
        let opened = rooms
            .open(&door, "pending-search", "main", true)
            .expect("the search opens");
        assert_eq!(opened.room.header.unwrap().subtitle, "Searching…");
        let channel = rooms.stacks["main"][0].ui.search_channel;
        let done = door.finish(channel);
        assert_eq!(rooms.changed(&door, [&*done]).len(), 1);
        let first = door.runs(channel);

        for table in ["note", "entity", "search:note", "backup"] {
            assert!(rooms.changed(&door, [table]).is_empty(), "{table}");
        }
        assert_eq!(door.runs(channel), first, "nothing it covers was written");

        for _ in 0..20 {
            assert!(rooms.changed(&door, ["photo", "search:photo"]).is_empty());
        }
        assert_eq!(door.runs(channel), first + 1);
        let entry = &rooms.stacks["main"][0];
        assert_eq!(
            entry.ui.search_hits()[0].id,
            format!("found-{first}"),
            "the old results stay while the new ones are looked for"
        );
        let shown = entry.last.as_ref().unwrap();
        assert!(shown.header.as_ref().unwrap().subtitle.is_empty());

        let done = door.finish(channel);
        let updated = rooms.changed(&door, [&*done]);
        assert_eq!(updated.len(), 1);
        assert_eq!(
            door.runs(channel),
            first + 2,
            "the writes that landed while it ran are one more search"
        );
        let done = door.finish(channel);
        rooms.changed(&door, [&*done]);
        assert_eq!(door.runs(channel), first + 2);
        assert_eq!(
            rooms.stacks["main"][0].ui.search_hits()[0].id,
            format!("found-{}", first + 2)
        );
    }

    #[test]
    fn a_covered_room_replays_its_pending_effect_result_when_uncovered() {
        let registry = Registry::new()
            .exact("effect", || {
                Box::new(EffectRoom {
                    child: false,
                    push_after_result: false,
                })
            })
            .exact("child", || {
                Box::new(EffectRoom {
                    child: true,
                    push_after_result: false,
                })
            });
        let door = TestDoor::default();
        let mut rooms = Rooms::new(registry);
        let parent = rooms
            .open(&door, "effect", "main", true)
            .expect("parent opens");
        let asked = rooms
            .event(
                &door,
                parent.instance,
                &wire::RoomEvent {
                    kind: Some(wire::room_event::Kind::Tap(wire::RoomTap {
                        selector_id: "ask".to_owned(),
                        ..Default::default()
                    })),
                },
            )
            .expect("ask is routed")
            .expect("ask rebuilds parent");
        let effect = rooms
            .take_effects()
            .into_iter()
            .next()
            .expect("parent requested one effect");
        let child = rooms
            .open(&door, "child", "main", false)
            .expect("child covers parent");

        assert!(
            rooms
                .event(
                    &door,
                    asked.instance,
                    &wire::RoomEvent {
                        kind: Some(wire::room_event::Kind::EffectResult(
                            wire::ShellEffectResult {
                                effect_id: effect.effect_id,
                                outcome: Some(wire::shell_effect_result::Outcome::Failed(
                                    wire::ShellFailed::default(),
                                ),),
                            },
                        )),
                    },
                )
                .expect("covered result is retained")
                .is_none()
        );

        let returned = rooms
            .event(
                &door,
                child.instance,
                &wire::RoomEvent {
                    kind: Some(wire::room_event::Kind::Tap(wire::RoomTap {
                        selector_id: "back".to_owned(),
                        ..Default::default()
                    })),
                },
            )
            .expect("back uncovers parent")
            .expect("parent is shown after replay");
        assert_eq!(returned.movement, super::Move::Pop);
        assert_eq!(
            returned
                .room
                .status_line
                .as_ref()
                .map(|status| status.sentence.as_str()),
            Some("effect completed")
        );
        assert!(rooms.stacks["main"][0].pending.is_empty());
        assert!(rooms.stacks["main"][0].deferred_effect_results.is_empty());
    }

    #[test]
    fn a_swap_replaces_only_the_room_on_top_and_back_reveals_the_one_below() {
        let registry = Registry::new()
            .exact("effect", || {
                Box::new(EffectRoom {
                    child: false,
                    push_after_result: false,
                })
            })
            .exact("child", || {
                Box::new(EffectRoom {
                    child: true,
                    push_after_result: false,
                })
            })
            .exact("swapper", || Box::new(SwapRoom));
        let door = TestDoor::default();
        let mut rooms = Rooms::new(registry);
        let root = rooms.open(&door, "effect", "main", true).unwrap();
        let swapper = rooms.open(&door, "swapper", "main", false).unwrap();
        let swapped = rooms
            .event(
                &door,
                swapper.instance,
                &wire::RoomEvent {
                    kind: Some(wire::room_event::Kind::Tap(wire::RoomTap {
                        selector_id: "swap".to_owned(),
                        ..Default::default()
                    })),
                },
            )
            .unwrap()
            .expect("the swap shows the new room");
        assert_eq!(swapped.movement, super::Move::Push);
        assert_eq!(swapped.depth, 2);
        assert_eq!(rooms.stacks["main"].len(), 2);
        let back = rooms
            .event(
                &door,
                swapped.instance,
                &wire::RoomEvent {
                    kind: Some(wire::room_event::Kind::Tap(wire::RoomTap {
                        selector_id: "back".to_owned(),
                        ..Default::default()
                    })),
                },
            )
            .unwrap()
            .expect("back shows the room below");
        assert_eq!(back.instance, root.instance);
        assert_eq!(back.movement, super::Move::Pop);
    }

    #[test]
    fn an_ordinary_back_keeps_the_pop_transition() {
        let registry = Registry::new()
            .exact("effect", || {
                Box::new(EffectRoom {
                    child: false,
                    push_after_result: false,
                })
            })
            .exact("child", || {
                Box::new(EffectRoom {
                    child: true,
                    push_after_result: false,
                })
            });
        let door = TestDoor::default();
        let mut rooms = Rooms::new(registry);
        rooms.open(&door, "effect", "main", true).unwrap();
        let child = rooms.open(&door, "child", "main", false).unwrap();
        let back = rooms
            .event(
                &door,
                child.instance,
                &wire::RoomEvent {
                    kind: Some(wire::room_event::Kind::Tap(wire::RoomTap {
                        selector_id: "back".to_owned(),
                        ..Default::default()
                    })),
                },
            )
            .unwrap()
            .expect("back shows the parent");
        assert_eq!(back.movement, super::Move::Pop);
        assert_eq!(back.depth, 1);
    }

    #[test]
    fn a_covered_effect_navigation_follows_the_back_transition_in_order() {
        let registry = Registry::new()
            .exact("effect", || {
                Box::new(EffectRoom {
                    child: false,
                    push_after_result: true,
                })
            })
            .exact("child", || {
                Box::new(EffectRoom {
                    child: true,
                    push_after_result: false,
                })
            });
        let door = TestDoor::default();
        let mut rooms = Rooms::new(registry);
        let parent = rooms.open(&door, "effect", "main", true).unwrap();
        let asked = rooms
            .event(
                &door,
                parent.instance,
                &wire::RoomEvent {
                    kind: Some(wire::room_event::Kind::Tap(wire::RoomTap {
                        selector_id: "ask".to_owned(),
                        ..Default::default()
                    })),
                },
            )
            .unwrap()
            .unwrap();
        let effect = rooms.take_effects().remove(0);
        let covered = rooms.open(&door, "child", "main", false).unwrap();
        rooms
            .event(
                &door,
                asked.instance,
                &wire::RoomEvent {
                    kind: Some(wire::room_event::Kind::EffectResult(
                        wire::ShellEffectResult {
                            effect_id: effect.effect_id,
                            outcome: Some(wire::shell_effect_result::Outcome::Failed(
                                wire::ShellFailed::default(),
                            )),
                        },
                    )),
                },
            )
            .unwrap();
        let popped = rooms
            .event(
                &door,
                covered.instance,
                &wire::RoomEvent {
                    kind: Some(wire::room_event::Kind::Tap(wire::RoomTap {
                        selector_id: "back".to_owned(),
                        ..Default::default()
                    })),
                },
            )
            .unwrap()
            .unwrap();
        let followup = rooms.take_transitions();
        assert_eq!(popped.movement, super::Move::Pop);
        assert_eq!(followup.len(), 1);
        assert_eq!(followup[0].movement, super::Move::Push);
        assert_eq!(followup[0].depth, 2);
        assert_eq!(rooms.depth("main"), 2);
    }

    #[test]
    fn rust_assigns_each_app_hue_and_generic_pages_inherit_their_parent() {
        for (route, expected) in [
            ("person/00000000-0000-7000-8000-000000000001", "people"),
            ("people/list/00000000-0000-7000-8000-000000000001", "people"),
            ("money/txn/00000000-0000-7000-8000-000000000001", "money"),
            (
                "photos/photo/00000000-0000-7000-8000-000000000001",
                "photos",
            ),
            ("locker/item/00000000-0000-7000-8000-000000000001", "locker"),
            ("docs/doc/00000000-0000-7000-8000-000000000001", "docs"),
            (
                "calendar/event/00000000-0000-7000-8000-000000000001",
                "calendar",
            ),
            (
                "reminders/task/00000000-0000-7000-8000-000000000001",
                "reminders",
            ),
            ("notes/note/00000000-0000-7000-8000-000000000001", "notes"),
            (
                "health/workout/00000000-0000-7000-8000-000000000001",
                "health",
            ),
        ] {
            assert_eq!(hue_key_for_room(route, ""), expected, "{route}");
        }
        assert_eq!(hue_key_for_room("organize/picker", "people"), "people");
        assert_eq!(hue_key_for_room("home", ""), "");
    }
}
