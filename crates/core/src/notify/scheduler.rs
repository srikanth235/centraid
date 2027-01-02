//! THE SCHEDULER (app-plane §9): one service over `reminder`. It keeps what a shell
//! last said (its platform cap, its zone, what the OS permits and holds), what other producers
//! want held (the backup's stale notices) and the set it last handed over, and answers each
//! refresh with the whole desired set, or nothing when the set has not moved.
//!
//! The set is declarative: `all` is everything that should be pending. A delivered banner leaves
//! only when its id is named in `cancel_delivered_ids`: its item was trashed, purged, finished or
//! moved while the banner's moment was still inside the keep window. Time passing never does it.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};

use centraid_api_proto::core_v1 as wire;
use centraid_vault::alerts::KEEP_PAST_MS;
use centraid_vault::rusqlite::Connection;
use centraid_vault::time::recurrence::parse_instant_ms;

use super::desired::{
    self, DEFAULT_BUTTON_CAP, DEFAULT_PENDING_CAP, DEFAULT_PLACE_CAP, Desired, Extra, Inputs, Words,
};
use super::snooze::Choices;
use crate::error::Result;

/// The tables whose commits can move the set.
const WATCHED: [&str; 20] = [
    "reminder",
    "birthday_alert",
    "birthday_alert_off",
    "birthday_snooze",
    "task",
    "event",
    "person_date",
    "person",
    "edge",
    "event_guest",
    "txn",
    "money_repeat",
    "money_repeat_term",
    "money_repeat_day",
    "photo",
    "activity",
    "locker_item_field",
    "medicine",
    "entity",
    "vault",
];

/// Whether a commit that wrote `table` can move the set.
#[must_use]
pub fn watches(table: &str) -> bool {
    WATCHED.contains(&table)
}

/// What a shell last said of the phone it runs on: its pending cap, its zone, its locale and
/// whether it keeps 12-hour time.
///
/// A fact of the phone, not of a vault, so a shelf's door and every vault core it opens share
/// one: a vault opened or brought to the front after the shell spoke reads its day in that zone.
#[derive(Clone)]
pub struct Said(Arc<Mutex<Phone>>);

struct Phone {
    cap: usize,
    buttons: usize,
    places: usize,
    zone: String,
    locale: String,
    twelve: bool,
}

impl Default for Said {
    fn default() -> Self {
        Self(Arc::new(Mutex::new(Phone {
            cap: DEFAULT_PENDING_CAP,
            buttons: DEFAULT_BUTTON_CAP,
            places: DEFAULT_PLACE_CAP,
            zone: "UTC".to_owned(),
            locale: String::new(),
            twelve: false,
        })))
    }
}

impl Said {
    fn lock(&self) -> std::sync::MutexGuard<'_, Phone> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[derive(Default)]
struct State {
    asking: bool,
    details: bool,
    snoozes: Choices,
    offers: BTreeMap<String, Offer>,
    delivered: BTreeSet<String>,
    known: BTreeMap<String, i64>,
    last: Option<Pushed>,
    /// The most recent OS answer, available to screen facts without a second permission store.
    facts: Option<wire::NotificationsScheduled>,
}

impl State {
    fn can_ask(&self) -> bool {
        use wire::NotificationPermission::{Denied, Granted};
        !matches!(
            self.facts
                .as_ref()
                .map(wire::NotificationsScheduled::permission),
            Some(Granted | Denied)
        )
    }
}

#[derive(Clone)]
struct Pushed {
    owner_vault_id: String,
    all: Vec<wire::PendingNotification>,
    live: Vec<String>,
    cancel: Vec<String>,
    categories: Vec<wire::NotificationCategory>,
    ask: bool,
}

/// What one producer wants held and which of its delivered notices are still wanted.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Offer {
    pub notices: Vec<Extra>,
    pub wanted: Vec<String>,
}

pub struct Scheduler {
    state: Mutex<State>,
    said: Said,
}

impl Default for Scheduler {
    fn default() -> Self {
        Self::new()
    }
}

impl Scheduler {
    #[must_use]
    pub fn new() -> Self {
        Self::sharing(Said::default())
    }

    /// A scheduler that reads the phone's cap, zone and locale from `said`, which other
    /// schedulers on the same phone also hear.
    #[must_use]
    pub fn sharing(said: Said) -> Self {
        Self {
            state: Mutex::new(State {
                details: true,
                ..State::default()
            }),
            said,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A shell opened: its cap, its zone, its locale.
    pub fn launched(&self, launched: &wire::NotifyLaunched) {
        {
            let mut phone = self.said.lock();
            if launched.pending_cap > 0 {
                phone.cap = launched.pending_cap as usize;
            }
            if launched.button_cap > 0 {
                phone.buttons = launched.button_cap as usize;
            }
            if launched.place_cap > 0 {
                phone.places = launched.place_cap as usize;
            }
            if !launched.zone.is_empty() {
                phone.zone.clone_from(&launched.zone);
            }
            phone.locale.clone_from(&launched.locale);
        }
    }

    /// How many places the phone watches at once.
    #[must_use]
    pub fn place_cap(&self) -> usize {
        self.said.lock().places
    }

    /// The member's zone, as the phone last said it.
    #[must_use]
    pub fn zone(&self) -> String {
        self.said.lock().zone.clone()
    }

    /// Whether the phone keeps 12-hour time, as it last said (`Environment.hour_cycle_12`): the
    /// one answer every room, widget and notification words a time by.
    #[must_use]
    pub fn hour_cycle_12(&self) -> bool {
        self.said.lock().twelve
    }

    pub(super) fn hear_clock(&self, twelve: bool, zone: Option<&str>) -> bool {
        let changed = {
            let mut phone = self.said.lock();
            let mut changed = std::mem::replace(&mut phone.twelve, twelve) != twelve;
            if let Some(zone) = zone
                && phone.zone != zone
            {
                zone.clone_into(&mut phone.zone);
                changed = true;
            }
            changed
        };
        if changed {
            self.lock().last = None;
        }
        changed
    }

    /// Show details on or off (the Settings row): a banner says only that one is due when off.
    pub fn set_details(&self, shown: bool) {
        self.lock().details = shown;
    }

    /// The three snoozes the member keeps on an alert (the Snooze sheet).
    pub fn set_snoozes(&self, choices: Choices) {
        self.lock().snoozes = choices;
    }

    /// A producer's word: its notices, and which of its delivered ones are still wanted. An empty
    /// offer withdraws it.
    pub fn offer(&self, producer: &str, offer: Offer) -> bool {
        let mut state = self.lock();
        if offer == Offer::default() {
            state.offers.remove(producer).is_some()
        } else {
            state.offers.insert(producer.to_owned(), offer.clone()) != Some(offer)
        }
    }

    /// The member said "Allow notifications": the next set asks the OS, once.
    pub fn ask_permission(&self) {
        let mut state = self.lock();
        state.asking = state.can_ask();
    }

    /// What the OS said after it applied a set.
    pub fn scheduled(&self, scheduled: &wire::NotificationsScheduled, owner_vault_id: &str) {
        let mut state = self.lock();
        state.facts = Some(scheduled.clone());
        if !state.can_ask() {
            state.asking = false;
        }
        state.delivered = scheduled
            .delivered
            .iter()
            .filter(|each| each.owner_vault_id == owner_vault_id)
            .map(|each| each.notification_id.clone())
            .collect();
    }

    /// The latest OS facts, if the shell has answered a schedule yet. Notification identities are
    /// removed before facts leave Core; screens only need permission and platform capability.
    #[must_use]
    pub fn facts(&self) -> Option<wire::NotificationsScheduled> {
        self.lock().facts.clone().map(|mut facts| {
            facts.held = 0;
            facts.delivered.clear();
            facts
        })
    }

    /// The set as it should be now. `None` when it is what the shell was last given.
    ///
    /// # Errors
    /// The vault's refusal to read the alert index.
    pub fn refresh(
        &self,
        connection: &Connection,
        owner_vault_id: &str,
        now_ms: i64,
        words: &dyn Words,
    ) -> Result<Option<wire::ScheduleNotifications>> {
        let (schedule, moved) = self.read(connection, owner_vault_id, now_ms, words)?;
        Ok(moved.then_some(schedule))
    }

    /// The set as it should be now, whether or not the event stream has given it already.
    ///
    /// # Errors
    /// As [`Self::refresh`].
    pub fn whole(
        &self,
        connection: &Connection,
        owner_vault_id: &str,
        now_ms: i64,
        words: &dyn Words,
    ) -> Result<wire::ScheduleNotifications> {
        Ok(self.read(connection, owner_vault_id, now_ms, words)?.0)
    }

    fn read(
        &self,
        connection: &Connection,
        owner_vault_id: &str,
        now_ms: i64,
        words: &dyn Words,
    ) -> Result<(wire::ScheduleNotifications, bool)> {
        let (zone, cap, buttons, place_cap, twelve) = {
            let phone = self.said.lock();
            (
                phone.zone.clone(),
                phone.cap,
                phone.buttons,
                phone.places,
                phone.twelve,
            )
        };
        let mut state = self.lock();
        let extras: Vec<Extra> = {
            let mut all: Vec<Extra> = state
                .offers
                .values()
                .flat_map(|offer| offer.notices.clone())
                .collect();
            all.sort_by(|a, b| (a.fire_at_ms, &a.id).cmp(&(b.fire_at_ms, &b.id)));
            all.dedup_by(|a, b| a.id == b.id);
            all
        };
        let wanted_by_producers: BTreeSet<String> = state
            .offers
            .values()
            .flat_map(|offer| offer.wanted.clone())
            .map(|id| desired::extra_id(owner_vault_id, &id))
            .collect();
        let Desired {
            all,
            live,
            has_deferred_alert,
        } = desired::desired(
            connection,
            &Inputs {
                now_ms,
                owner_vault_id,
                zone: &zone,
                twelve,
                cap,
                place_cap,
                details: state.details,
                words,
                extras: &extras,
            },
        )?;
        let wanted: BTreeSet<&str> = all
            .iter()
            .map(|each| each.notification_id.as_str())
            .chain(live.iter().map(String::as_str))
            .chain(wanted_by_producers.iter().map(String::as_str))
            .collect();
        let inside_keep = |id: &str, fire: Option<i64>| {
            let fire = fire.or_else(|| desired::fire_key_of(id).and_then(parse_instant_ms));
            fire.is_none_or(|fire| fire > now_ms - KEEP_PAST_MS)
        };
        let mut cancel: BTreeSet<String> = BTreeSet::new();
        for (id, fire) in &state.known {
            if !wanted.contains(id.as_str()) && inside_keep(id, Some(*fire)) {
                cancel.insert(id.clone());
            }
        }
        for id in &state.delivered {
            if id.starts_with("alert|") && !wanted.contains(id.as_str()) && inside_keep(id, None) {
                cancel.insert(id.clone());
            }
        }
        let ends = |each: &wire::PendingNotification| {
            if each.place.is_some() {
                i64::MAX
            } else {
                each.fire_at_ms
            }
        };
        let mut known: BTreeMap<String, i64> = all
            .iter()
            .map(|each| (each.notification_id.clone(), ends(each)))
            .collect();
        for id in &live {
            let fire = desired::fire_key_of(id)
                .and_then(parse_instant_ms)
                .unwrap_or(now_ms);
            known.entry(id.clone()).or_insert(fire);
        }
        state.known = known;
        let ask = state.asking && (!all.is_empty() || has_deferred_alert);
        let pushed = Pushed {
            owner_vault_id: owner_vault_id.to_owned(),
            all,
            live,
            cancel: cancel.into_iter().collect(),
            categories: desired::categories(words, state.snoozes, buttons),
            ask,
        };
        let same = state.last.as_ref().is_some_and(|last| {
            last.owner_vault_id == pushed.owner_vault_id
                && last.all == pushed.all
                && last.live == pushed.live
                && last.categories == pushed.categories
                && last.ask == pushed.ask
        });
        let moved = !same || !pushed.cancel.is_empty();
        let schedule = wire::ScheduleNotifications {
            all: pushed.all.clone(),
            categories: pushed.categories.clone(),
            ask_permission: pushed.ask,
            channel_name: words.channel_name(),
            live_ids: pushed.live.clone(),
            backup_channel_name: words.backup_channel_name(),
            completed_answers: Vec::new(),
            cancel_delivered_ids: pushed.cancel.clone(),
            owner_vault_id: pushed.owner_vault_id.clone(),
        };
        state.last = Some(pushed);
        Ok((schedule, moved))
    }
}
