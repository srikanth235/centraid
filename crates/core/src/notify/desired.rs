//! THE DESIRED SET (app-plane §9): every notification the phone should hold, read from the
//! vault's alert index. The vault already holds each reminder's next firing, minus a `snooze`
//! (`centraid_vault::alerts`); this module only reads the soonest ones that fit the platform's
//! cap, words them and tells the shell which delivered ones are no longer wanted.
//!
//! A birthday that one choice alerts for is worked out here, from the days this plan looks ahead.
//!
//! A person's date and a Locker date fire at 09:00 local on the day; a Locker alert says only
//! that something in Locker expires soon, and names no item and no field. A repeating payment that
//! asks sounds at 09:00 on its day until it is answered, unless a bill reminder already covers the
//! day.
//!
//! A PLACE ALERT has no moment: the phone's own system watches the place, so the item carries the
//! place and no time, takes its slot before the timed ones, and stays wanted until its reminder is
//! done, trashed or moved. A phone watches only so many; the first of them in the vault's order are
//! held and the rest wait.
//!
//! WHEN THE CAP CANNOT HOLD EVERY ALERT, the last slot is "Reminders paused": it sounds with the
//! last alert held, so the member learns reminders have stopped before one is missed; opening
//! Centraid refills the cap. It is the only notification Centraid sends about itself and has no
//! buttons (the NotifyPaused board).

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::money::repeats::{self, Repeat};
use centraid_vault::alerts::birthdays;
use centraid_vault::alerts::places::{self, PlaceAlert};
use centraid_vault::alerts::{self, Alert, DAY_ALERT_TIME, KEEP_PAST_MS, Notice, Timing};
use centraid_vault::clock::format_iso_ms;
use centraid_vault::rusqlite::Connection;
use centraid_vault::time::recurrence::parse_instant_ms;
use centraid_vault::time::zone::{FireZone, parse_wall_iso, wall_epoch, wall_from_epoch};

use super::snooze::{Choice, Choices};
use crate::device::open_url;
use crate::error::{CoreError, Result};

pub const HORIZON_DAYS: i64 = 90;
const DAY_MS: i64 = 86_400_000;
/// The most delivered ids named at once.
pub const LIVE_CAP: usize = 64;
/// Floating alerts are queried from a lookback window to account for wall-clock shifts. Refill
/// slots those already-fired rows consume before applying the platform cap.
const FLOATING_SPARE: usize = 64;
/// What iOS keeps pending for one app; a shell that knows better says so at launch.
pub const DEFAULT_PENDING_CAP: usize = 64;
/// What iOS draws on one notification; a shell that draws fewer says so at launch.
pub const DEFAULT_BUTTON_CAP: usize = 4;
/// The places iOS watches for one app; a shell that knows better says so at launch.
pub const DEFAULT_PLACE_CAP: usize = 20;
/// The slots of the cap kept for notices that are no item's reminder: the backup's, and Health's.
pub const EXTRA_RESERVE: usize = 4;

const AT_A_PLACE: &str = "place:";

pub const THREAD_REMINDERS: &str = "reminders";
pub const THREAD_CALENDAR: &str = "calendar";
pub const THREAD_MONEY: &str = "money";
pub const THREAD_BACKUP: &str = "backup";
pub const CHANNEL_BACKUP: &str = "backup";

/// A medicine whose supply runs low: the same record, with no dose to take or skip.
const SUPPLY: &str = "medicine_supply";
/// The one alert of the cycle, which is no row of the vault.
pub const CYCLE: &str = "cycle";
/// What a repeating payment's alert is called in its category and its link. It is no entity kind.
pub const PAYMENT_KIND: &str = "money_repeat";

/// The category of a reminder target's alerts: one per `reminder_target` kind (D4).
#[must_use]
pub fn category_of(kind: &str) -> String {
    format!("alert.{kind}")
}

/// The moment of the dose a medicine's alert rings for; `None` for its supply and for every other kind.
fn dose_of(notice: &Notice) -> Option<&str> {
    notice.at.as_deref().filter(|_| notice.kind == "medicine")
}

/// The words a notification says. Every sentence is the catalogue's; the scheduler only picks one.
pub trait Words: Send + Sync + crate::device::widget::Words {
    /// Title and body of an alert of an event, a task or a person's date.
    /// `zone` is the member's, in which a zoned instant is read; `fire_ms` is the instant the
    /// notification sounds, so a relative day ("Today", "Tomorrow") is read from the day it
    /// sounds, not the day it was scheduled. `twelve` is the phone's 12-hour setting: the time reads
    /// `9:00 AM` and not `09:00`.
    fn alert(&self, notice: &Notice, zone: &str, fire_ms: i64, twelve: bool) -> (String, String);
    /// Title and body of a place alert: the reminder, and "You’ve arrived at Corner Market".
    fn at_place(&self, place: &PlaceAlert) -> (String, String);
    /// Title and body when the member keeps details off: it says only that one is due.
    fn private(&self, kind: &str) -> (String, String);
    fn payment(&self, repeat: &Repeat) -> (String, String);
    /// Title and body of a Locker alert: "An item in Locker expires soon", and nothing else.
    fn locker(&self) -> (String, String);
    /// Title and body of the notice that the cap is full: "Reminders paused".
    fn paused(&self) -> (String, String);
    fn done_label(&self) -> String;
    fn taken_label(&self) -> String;
    fn skip_label(&self) -> String;
    /// The title of the alert that a rest between sets has ended.
    fn rest_over(&self) -> String;
    /// A snooze as a button: "In 10 minutes".
    fn snooze(&self, choice: Choice) -> String;
    /// The button that opens the Snooze sheet: "Snooze…".
    fn snooze_more(&self) -> String;
    fn channel_name(&self) -> String;
    fn backup_channel_name(&self) -> String;
}

/// What a tap on a notice opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Opens {
    Nothing,
    Backup,
    /// The cycle, whose notice also offers the member's snoozes.
    Cycle,
    Gym,
}

/// A notice that is no item's reminder: the backup's stale warnings, the cycle's, a rest's end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Extra {
    pub id: String,
    pub backup: bool,
    pub fire_at_ms: i64,
    pub title: String,
    pub body: String,
    pub opens: Opens,
}

pub struct Inputs<'a> {
    pub now_ms: i64,
    /// Stable identity of the vault that owns this schedule.
    pub owner_vault_id: &'a str,
    pub zone: &'a str,
    /// The phone keeps 12-hour time.
    pub twelve: bool,
    /// The most notifications the platform keeps pending, extras included.
    pub cap: usize,
    /// The most places the platform watches.
    pub place_cap: usize,
    pub details: bool,
    pub words: &'a dyn Words,
    pub extras: &'a [Extra],
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Desired {
    pub has_deferred_alert: bool,
    /// Pending: soonest first, at most the cap.
    pub all: Vec<wire::PendingNotification>,
    /// Delivered ones still wanted: they fired inside the keep window and their item stands.
    pub live: Vec<String>,
}

/// The actions every category carries: Done on a task's alert, Taken and Skip on a dose's, then the
/// member's three snoozes. A phone that draws fewer buttons gets the first ones that fit and the key
/// to the sheet that holds them all.
#[must_use]
pub fn categories(
    words: &dyn Words,
    choices: Choices,
    buttons: usize,
) -> Vec<wire::NotificationCategory> {
    let plain = |verb: wire::NotificationVerb, label: String| wire::NotificationAction {
        verb: verb as i32,
        label,
        snooze: String::new(),
    };
    let snoozes = choices.all().map(|choice| wire::NotificationAction {
        verb: wire::NotificationVerb::Snooze as i32,
        label: words.snooze(choice),
        snooze: choice.id(),
    });
    let more = plain(wire::NotificationVerb::SnoozeMore, words.snooze_more());
    alerts::TARGET_KINDS
        .into_iter()
        .chain([SUPPLY, CYCLE, PAYMENT_KIND])
        .map(|kind| {
            let mut actions = match kind {
                "task" => vec![plain(wire::NotificationVerb::Done, words.done_label())],
                "medicine" => vec![
                    plain(wire::NotificationVerb::Done, words.taken_label()),
                    plain(wire::NotificationVerb::Skip, words.skip_label()),
                ],
                _ => Vec::new(),
            };
            let left = buttons.saturating_sub(actions.len());
            if snoozes.len() <= left {
                actions.extend(snoozes.iter().cloned());
            } else {
                actions.extend(snoozes.iter().take(left.saturating_sub(1)).cloned());
                actions.push(more.clone());
            }
            wire::NotificationCategory {
                category_id: category_of(kind),
                actions,
            }
        })
        .collect()
}

fn local_of(zone: &FireZone, ms: i64) -> String {
    let at = zone.zoned_parts(ms);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}",
        at.year, at.month, at.day, at.hour, at.minute
    )
}

fn floating_key(ms: i64) -> String {
    let wall = wall_from_epoch(ms);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}",
        wall.year, wall.month, wall.day, wall.hour, wall.minute
    )
}

/// The instant an alert fires.
fn fire_ms(timing: Timing, fire_key: &str, zone: &FireZone) -> Option<i64> {
    match timing {
        Timing::Fixed => parse_instant_ms(fire_key),
        Timing::Floating => {
            let wall = parse_wall_iso(fire_key)?;
            parse_instant_ms(&zone.resolve_wall_time_forward(wall).instant)
        }
    }
}

struct Asked {
    repeat: Repeat,
    day: String,
    timing: Timing,
    fire_key: String,
}

enum Due {
    Item(Alert),
    Birthday(Box<(Alert, Notice)>),
    Payment(Box<Asked>),
}

impl Due {
    fn id(&self) -> &str {
        match self {
            Self::Item(alert) => &alert.reminder_id,
            Self::Birthday(birthday) => &birthday.0.reminder_id,
            Self::Payment(asked) => &asked.repeat.id,
        }
    }

    fn day(&self) -> &str {
        match self {
            Self::Item(_) | Self::Birthday(_) => "",
            Self::Payment(asked) => &asked.day,
        }
    }
}

fn payments(
    connection: &Connection,
    zone: &FireZone,
    from_ms: i64,
    to_ms: i64,
) -> Result<Vec<(i64, Box<Asked>)>> {
    let day_of = |ms: i64| local_of(zone, ms)[..10].to_owned();
    let earliest = day_of(from_ms - KEEP_PAST_MS - HORIZON_DAYS * DAY_MS);
    let windows = repeats::asked(connection, &earliest, &day_of(to_ms)).map_err(|error| {
        CoreError::Invariant {
            context: format!("the payments that ask will not read: {error}"),
        }
    })?;
    let mut due = Vec::new();
    for window in windows {
        for day in &window.days {
            if window.linked_bill_days.contains(day) {
                continue;
            }
            let (timing, fire_key) = match &window.snoozed {
                Some((snoozed, until)) if snoozed == day => (Timing::Fixed, format_iso_ms(*until)),
                _ => (Timing::Floating, format!("{day}T{DAY_ALERT_TIME}")),
            };
            let Some(fire) = fire_ms(timing, &fire_key, zone) else {
                continue;
            };
            if (from_ms..=to_ms).contains(&fire) {
                due.push((
                    fire,
                    Box::new(Asked {
                        repeat: window.repeat.clone(),
                        day: day.clone(),
                        timing,
                        fire_key,
                    }),
                ));
            }
        }
    }
    Ok(due)
}

/// The stable id of one firing of one reminder.
#[must_use]
pub fn id_of(owner_vault_id: &str, reminder_id: &str, fire_key: &str) -> String {
    format!("alert|{owner_vault_id}|{reminder_id}|{fire_key}")
}

/// The stable id of a reminder's place alert: a place, a way or a snooze that
/// changes is another alert, so the one already rung comes down.
#[must_use]
pub fn place_id_of(owner_vault_id: &str, place: &PlaceAlert) -> String {
    let way = if place.leave { "leave" } else { "enter" };
    let snooze = place.snoozed_until.unwrap_or_default();
    let key = format!(
        "{AT_A_PLACE}{},{},{},{way},{snooze}",
        place.lat, place.lon, place.radius_m
    );
    id_of(owner_vault_id, &place.task_id, &key)
}

/// Whether an alert id is a place's, which no moment ends.
#[must_use]
pub fn rings_at_a_place(id: &str) -> bool {
    fire_key_of(id).is_some_and(|key| key.starts_with(AT_A_PLACE))
}

/// The fire key an alert id carries.
#[must_use]
pub fn fire_key_of(id: &str) -> Option<&str> {
    let rest = id.strip_prefix("alert|")?;
    let parts: Vec<_> = rest.split('|').collect();
    match parts.as_slice() {
        // Old in-memory schedule ids remain readable while an existing scheduler drains them.
        [_, fire_key] => Some(fire_key),
        [_, _, fire_key] => Some(fire_key),
        _ => None,
    }
}

pub(crate) fn extra_id(owner_vault_id: &str, id: &str) -> String {
    format!("extra|{owner_vault_id}|{id}")
}

/// The stable id of a vault's "Reminders paused" notice.
#[must_use]
pub fn paused_id(owner_vault_id: &str) -> String {
    format!("paused|{owner_vault_id}")
}

fn paused_of(fire: i64, zone: &FireZone, inputs: &Inputs<'_>) -> wire::PendingNotification {
    let (title, body) = inputs.words.paused();
    wire::PendingNotification {
        notification_id: paused_id(inputs.owner_vault_id),
        owner_vault_id: inputs.owner_vault_id.to_owned(),
        fire_local: local_of(zone, fire),
        zone: zone.name().to_owned(),
        fire_at_ms: fire,
        title,
        body,
        thread_id: THREAD_REMINDERS.to_owned(),
        ..wire::PendingNotification::default()
    }
}

fn pending_of(
    alert: &Alert,
    notice: &Notice,
    fire: i64,
    zone: &FireZone,
    inputs: &Inputs<'_>,
) -> wire::PendingNotification {
    let (title, body) = if notice.kind == "locker_item" {
        inputs.words.locker()
    } else if inputs.details {
        inputs.words.alert(notice, inputs.zone, fire, inputs.twelve)
    } else {
        inputs.words.private(&notice.kind)
    };
    let thread = if matches!(notice.kind.as_str(), "task" | "medicine") {
        THREAD_REMINDERS
    } else {
        THREAD_CALENDAR
    };
    let dose = dose_of(notice);
    let category = if notice.kind == "medicine" && dose.is_none() {
        SUPPLY
    } else {
        &notice.kind
    };
    let reminder_id = alerts::firing_id(&alert.reminder_id, dose);
    wire::PendingNotification {
        notification_id: id_of(inputs.owner_vault_id, &alert.reminder_id, &alert.fire_key),
        owner_vault_id: inputs.owner_vault_id.to_owned(),
        follows_device_zone: alert.timing == Timing::Floating,
        fire_local: local_of(zone, fire),
        zone: zone.name().to_owned(),
        fire_at_ms: fire,
        title,
        body,
        category_id: category_of(category),
        thread_id: thread.to_owned(),
        immediate: false,
        channel_id: String::new(),
        source_fingerprint: String::new(),
        open_url: open_url::link_owned(&notice.kind, &notice.entity_id, inputs.owner_vault_id),
        entity_id: notice.entity_id.clone(),
        snooze_url: open_url::snooze_owned(
            &notice.kind,
            &notice.entity_id,
            &reminder_id,
            inputs.owner_vault_id,
        ),
        reminder_id,
        place: None,
    }
}

fn payment_of(
    asked: &Asked,
    fire: i64,
    zone: &FireZone,
    inputs: &Inputs<'_>,
) -> wire::PendingNotification {
    let (title, body) = if inputs.details {
        inputs.words.payment(&asked.repeat)
    } else {
        inputs.words.private(PAYMENT_KIND)
    };
    let id = &asked.repeat.id;
    wire::PendingNotification {
        notification_id: id_of(inputs.owner_vault_id, id, &asked.fire_key),
        owner_vault_id: inputs.owner_vault_id.to_owned(),
        follows_device_zone: asked.timing == Timing::Floating,
        fire_local: local_of(zone, fire),
        zone: zone.name().to_owned(),
        fire_at_ms: fire,
        title,
        body,
        category_id: category_of(PAYMENT_KIND),
        thread_id: THREAD_MONEY.to_owned(),
        open_url: open_url::link_owned(PAYMENT_KIND, id, inputs.owner_vault_id),
        entity_id: id.clone(),
        reminder_id: asked.day.clone(),
        snooze_url: open_url::snooze_owned(PAYMENT_KIND, id, &asked.day, inputs.owner_vault_id),
        ..wire::PendingNotification::default()
    }
}

fn place_of(place: &PlaceAlert, inputs: &Inputs<'_>) -> wire::PendingNotification {
    let (title, body) = if inputs.details {
        inputs.words.at_place(place)
    } else {
        inputs.words.private("task")
    };
    wire::PendingNotification {
        notification_id: place_id_of(inputs.owner_vault_id, place),
        owner_vault_id: inputs.owner_vault_id.to_owned(),
        title,
        body,
        category_id: category_of("task"),
        thread_id: THREAD_REMINDERS.to_owned(),
        open_url: open_url::link_owned("task", &place.task_id, inputs.owner_vault_id),
        entity_id: place.task_id.clone(),
        reminder_id: place.task_id.clone(),
        snooze_url: open_url::snooze_owned(
            "task",
            &place.task_id,
            &place.task_id,
            inputs.owner_vault_id,
        ),
        place: Some(wire::PendingPlace {
            lat: place.lat,
            lon: place.lon,
            radius_m: place.radius_m,
            leave: place.leave,
        }),
        ..wire::PendingNotification::default()
    }
}

fn extra_of(extra: &Extra, zone: &FireZone, owner_vault_id: &str) -> wire::PendingNotification {
    let cycle = extra.opens == Opens::Cycle;
    wire::PendingNotification {
        notification_id: extra_id(owner_vault_id, &extra.id),
        owner_vault_id: owner_vault_id.to_owned(),
        fire_local: local_of(zone, extra.fire_at_ms),
        zone: zone.name().to_owned(),
        fire_at_ms: extra.fire_at_ms,
        title: extra.title.clone(),
        body: extra.body.clone(),
        thread_id: if extra.backup {
            THREAD_BACKUP
        } else {
            THREAD_REMINDERS
        }
        .to_owned(),
        channel_id: if extra.backup { CHANNEL_BACKUP } else { "" }.to_owned(),
        open_url: match extra.opens {
            Opens::Nothing => String::new(),
            Opens::Backup => open_url::backup_home_owned(owner_vault_id),
            Opens::Cycle => open_url::link_owned("cycle_day", "cycle", owner_vault_id),
            Opens::Gym => open_url::link_owned("workout", "gym", owner_vault_id),
        },
        category_id: if cycle {
            category_of(CYCLE)
        } else {
            String::new()
        },
        reminder_id: if cycle { CYCLE } else { "" }.to_owned(),
        ..wire::PendingNotification::default()
    }
}

/// Everything the phone should hold, and what it may keep on screen.
///
/// # Errors
/// The vault's refusal to read the alert index.
pub fn desired(connection: &Connection, inputs: &Inputs<'_>) -> Result<Desired> {
    if inputs.owner_vault_id.is_empty() {
        return Err(CoreError::InvalidRequest {
            detail: "a notification schedule must identify its owning vault".to_owned(),
        });
    }
    let zone = FireZone::named(inputs.zone)
        .or_else(|_| FireZone::named("UTC"))
        .map_err(|error| CoreError::Invariant {
            context: format!("no zone to read alerts in: {error:?}"),
        })?;
    let now = inputs.now_ms;
    let horizon = now + HORIZON_DAYS * DAY_MS;
    let extras: Vec<&Extra> = inputs
        .extras
        .iter()
        .filter(|extra| extra.fire_at_ms >= now)
        .take(EXTRA_RESERVE)
        .collect();
    let watched = places::watched(
        connection,
        inputs
            .place_cap
            .min(inputs.cap.saturating_sub(extras.len())),
    )
    .map_err(|error| CoreError::Invariant {
        context: format!("the place alerts will not read: {error}"),
    })?;
    let room = inputs.cap.saturating_sub(extras.len() + watched.len());
    let wall_now = wall_epoch(zone.zoned_parts(now));
    let ahead = alerts::next(
        connection,
        &format_iso_ms(now),
        &floating_key(wall_now - alerts::FLOATING_SLACK_MS),
        room.saturating_add(FLOATING_SPARE),
    )
    .map_err(|error| CoreError::Invariant {
        context: format!("the alert index will not read: {error}"),
    })?;
    let asked = payments(connection, &zone, now - KEEP_PAST_MS, horizon)?;
    let mut timed: Vec<(i64, Due)> = ahead
        .into_iter()
        .filter_map(|alert| {
            fire_ms(alert.timing, &alert.fire_key, &zone).map(|fire| (fire, Due::Item(alert)))
        })
        .filter(|(fire, _)| *fire >= now)
        .collect();
    let mut rang = Vec::new();
    for (fire, payment) in asked {
        if fire <= now {
            rang.push((fire, payment));
        } else {
            timed.push((fire, Due::Payment(payment)));
        }
    }
    let birthdays_read = |error| CoreError::Invariant {
        context: format!("the birthdays will not read: {error}"),
    };
    let birthdays_on = birthdays::Rule::read(connection)
        .map_err(birthdays_read)?
        .on;
    let has_deferred_alert = birthdays_on || timed.iter().any(|(fire, _)| *fire > horizon);
    timed.retain(|(fire, _)| *fire <= horizon);
    for (alert, notice) in
        birthdays::between(connection, &zone, now, horizon, room.saturating_add(1))
            .map_err(birthdays_read)?
    {
        if let Some(fire) = fire_ms(alert.timing, &alert.fire_key, &zone)
            .filter(|fire| (now..=horizon).contains(fire))
        {
            timed.push((fire, Due::Birthday(Box::new((alert, notice)))));
        }
    }
    timed.sort_by(|a, b| (a.0, a.1.id(), a.1.day()).cmp(&(b.0, b.1.id(), b.1.day())));
    // With one slot the alert is worth more than the notice that it is the last.
    let overflows = timed.len() > room && room > 1;
    timed.truncate(if overflows {
        room.saturating_sub(1)
    } else {
        room
    });
    let reminder_ids: Vec<&str> = timed
        .iter()
        .filter_map(|(_, due)| match due {
            Due::Item(alert) => Some(alert.reminder_id.as_str()),
            Due::Birthday(_) | Due::Payment(_) => None,
        })
        .collect();
    let notices =
        alerts::notices_for(connection, &reminder_ids).map_err(|error| CoreError::Invariant {
            context: format!("the alerts' notices will not read: {error}"),
        })?;
    let mut all = Vec::with_capacity(timed.len() + extras.len());
    for (fire, due) in &timed {
        match due {
            Due::Item(alert) => {
                let key = (alert.reminder_id.clone(), alert.fire_key.clone());
                if let Some(notice) = notices.get(&key) {
                    all.push(pending_of(alert, notice, *fire, &zone, inputs));
                }
            }
            Due::Birthday(birthday) => {
                all.push(pending_of(&birthday.0, &birthday.1, *fire, &zone, inputs));
            }
            Due::Payment(asked) => all.push(payment_of(asked, *fire, &zone, inputs)),
        }
    }
    if overflows && let Some((last_held, _)) = timed.last() {
        all.push(paused_of(*last_held, &zone, inputs));
    }
    all.extend(
        extras
            .iter()
            .map(|extra| extra_of(extra, &zone, inputs.owner_vault_id)),
    );
    all.extend(watched.iter().map(|place| place_of(place, inputs)));
    all.sort_by(|a, b| (a.fire_at_ms, &a.notification_id).cmp(&(b.fire_at_ms, &b.notification_id)));

    let recent = alerts::recent(
        connection,
        (&format_iso_ms(now - KEEP_PAST_MS), &format_iso_ms(now)),
        (
            &floating_key(wall_now - KEEP_PAST_MS - alerts::FLOATING_SLACK_MS),
            &floating_key(wall_now + alerts::FLOATING_SLACK_MS),
        ),
        LIVE_CAP,
    )
    .map_err(|error| CoreError::Invariant {
        context: format!("the delivered alerts will not read: {error}"),
    })?;
    let birthdays = birthdays::between(connection, &zone, now - KEEP_PAST_MS, now, LIVE_CAP)
        .map_err(birthdays_read)?;
    let mut live: Vec<(i64, String)> = recent
        .into_iter()
        .chain(birthdays.into_iter().map(|(alert, _)| alert))
        .filter_map(|alert| {
            fire_ms(alert.timing, &alert.fire_key, &zone)
                .filter(|fire| *fire <= now && *fire > now - KEEP_PAST_MS)
                .map(|fire| {
                    (
                        fire,
                        id_of(inputs.owner_vault_id, &alert.reminder_id, &alert.fire_key),
                    )
                })
        })
        .chain(rang.iter().map(|(fire, asked)| {
            (
                *fire,
                id_of(inputs.owner_vault_id, &asked.repeat.id, &asked.fire_key),
            )
        }))
        .collect();
    live.sort_by(|a, b| b.cmp(a));
    live.truncate(LIVE_CAP);
    Ok(Desired {
        has_deferred_alert,
        all,
        live: live.into_iter().map(|(_, id)| id).collect(),
    })
}
