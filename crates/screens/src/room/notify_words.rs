//! Localized words used by the core notification scheduler.

use centraid_api_proto::core_v1 as wire;
use centraid_core::notify::Words;
use centraid_domain::apps::money::repeats::Repeat;
use centraid_vault::alerts::Notice;
use centraid_vault::alerts::places::PlaceAlert;
use centraid_vault::time::recurrence::parse_instant_ms;
use centraid_vault::time::zone::FireZone;

use crate::kit::civil::{self, HourCycle};
use crate::strings::{Locale, fill, money, reminders, room as words};

pub struct Catalogue {
    pub locale: Locale,
}

impl Default for Catalogue {
    fn default() -> Self {
        Self { locale: Locale::En }
    }
}

impl Catalogue {
    /// "Tomorrow at 09:00 · Home": the day as it reads from the day the notification sounds, the
    /// time when the item has one, the place when it has one. A zoned instant is read in the
    /// member's zone, a floating wall clock as it is, a date with no time.
    fn when(&self, notice: &Notice, zone: &str, fire_ms: i64, cycle: HourCycle) -> String {
        let Some(at) = notice.at.as_deref() else {
            return String::new();
        };
        let Ok(zone) = FireZone::named(zone).or_else(|_| FireZone::named("UTC")) else {
            return String::new();
        };
        let (day, time) = match notice.timing.as_str() {
            "zoned" => {
                let Some(ms) = parse_instant_ms(at) else {
                    return String::new();
                };
                let wall = zone.zoned_parts(ms);
                (
                    format!("{:04}-{:02}-{:02}", wall.year, wall.month, wall.day),
                    Some(format!("{:02}:{:02}", wall.hour, wall.minute)),
                )
            }
            "floating" => {
                let (day, time) = at.split_once('T').unwrap_or((at, ""));
                (day.to_owned(), (!time.is_empty()).then(|| time.to_owned()))
            }
            _ => (at.to_owned(), None),
        };
        let fire = zone.zoned_parts(fire_ms);
        let fire_day = format!("{:04}-{:02}-{:02}", fire.year, fire.month, fire.day);
        let day_text = civil::short(self.locale, &day, &fire_day);
        let mut text = match time {
            Some(time) => fill(
                &words::notify_day_at_time(self.locale),
                &[
                    ("day", &day_text),
                    ("time", &civil::time_for(self.locale, &time, cycle)),
                ],
            ),
            None => day_text,
        };
        if let Some(place) = notice.place.as_deref() {
            text = fill(
                &words::notify_with_place(self.locale),
                &[("when", &text), ("place", place)],
            );
        }
        text
    }
}

impl centraid_core::device::widget::Words for Catalogue {
    fn title(&self) -> String {
        words::widget_up_next(self.locale)
    }

    fn empty(&self) -> String {
        words::widget_nothing(self.locale)
    }

    fn stale_sentence(&self) -> String {
        words::widget_stale(self.locale)
    }

    fn counts(&self, events: u64, tasks: u64) -> String {
        [
            (events > 0).then(|| words::widget_events(self.locale, events)),
            (tasks > 0).then(|| words::widget_tasks(self.locale, tasks)),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ")
    }

    fn reminders(&self, count: u64) -> String {
        use crate::strings::home;
        if count == 0 {
            home::tile_reminders_none(self.locale)
        } else {
            fill(
                &home::tile_reminders_count(self.locale),
                &[("n", &count.to_string())],
            )
        }
    }

    fn overdue(&self, count: u64) -> String {
        fill(
            &words::widget_overdue(self.locale),
            &[("n", &count.to_string())],
        )
    }

    fn starred(&self, count: u64) -> String {
        fill(
            &words::widget_starred(self.locale),
            &[("n", &count.to_string())],
        )
    }

    fn health_nothing_yet(&self) -> String {
        crate::strings::health::summary_today_nothing(self.locale)
    }

    fn nothing_else(&self) -> String {
        words::widget_nothing_else(self.locale)
    }

    fn tomorrow(&self) -> String {
        words::widget_tomorrow(self.locale)
    }

    fn time(&self, hhmm: Option<&str>, twelve: bool) -> String {
        hhmm.map_or_else(
            || crate::strings::shared::all_day(self.locale),
            |hhmm| civil::time_for(self.locale, hhmm, HourCycle::of(twelve)),
        )
    }
}

impl Words for Catalogue {
    fn alert(&self, notice: &Notice, zone: &str, fire_ms: i64, twelve: bool) -> (String, String) {
        let title = if notice.title.trim().is_empty() {
            words::notify_untitled(self.locale)
        } else {
            notice.title.clone()
        };
        let when = self.when(notice, zone, fire_ms, HourCycle::of(twelve));
        let body = match notice.kind.as_str() {
            "task" if notice.crossing.is_some() => super::reminder_place::rang(
                notice.place.as_deref(),
                notice.crossing.as_deref() == Some("leave"),
            ),
            "event" | "task" => when,
            "medicine" if notice.what.is_none() => {
                crate::strings::health::medicine_low(self.locale)
            }
            "medicine" => [notice.what.as_deref(), notice.note.as_deref()]
                .into_iter()
                .flatten()
                .filter(|part| !part.trim().is_empty())
                .collect::<Vec<_>>()
                .join(" · "),
            "person" if notice.what.is_none() => crate::strings::people::keep_in_touch(self.locale),
            kind => {
                let what = match notice.what.as_deref() {
                    Some("birthday") => words::notify_birthday(self.locale),
                    Some("anniversary") => words::notify_anniversary(self.locale),
                    Some(label) if !label.is_empty() => label.to_owned(),
                    _ => words::notify_date(self.locale),
                };
                days_ahead(notice, zone, fire_ms)
                    .filter(|_| kind == "person")
                    .map_or(what.clone(), |days| {
                        super::people::upcoming_words(&what, days)
                    })
            }
        };
        (title, body)
    }

    fn at_place(&self, place: &PlaceAlert) -> (String, String) {
        let title = if place.title.trim().is_empty() {
            words::notify_untitled(self.locale)
        } else {
            place.title.clone()
        };
        let body = super::reminder_place::rang(place.name.as_deref(), place.leave);
        (title, body)
    }

    fn private(&self, kind: &str) -> (String, String) {
        let title = match kind {
            "medicine" | "cycle_day" | "workout" => {
                let title = crate::strings::health::private_alert(self.locale);
                return (title, String::new());
            }
            "event" => words::notify_private_event(self.locale),
            "task" => words::notify_private_task(self.locale),
            centraid_core::notify::PAYMENT_KIND => money::due_private(self.locale),
            _ => words::notify_private_date(self.locale),
        };
        (title, words::notify_private_body(self.locale))
    }

    fn payment(&self, repeat: &Repeat) -> (String, String) {
        let payment = &repeat.term.payment;
        let amount =
            super::money::fmt_minor(payment.amount_minor.saturating_abs(), &repeat.currency);
        (
            fill(
                &money::due_alert(self.locale),
                &[("name", &payment.title), ("amount", &amount)],
            ),
            money::due_alert_body(self.locale),
        )
    }

    fn locker(&self) -> (String, String) {
        (words::notify_locker_title(self.locale), String::new())
    }

    fn paused(&self) -> (String, String) {
        (
            words::notify_paused_title(self.locale),
            words::notify_paused_body(self.locale),
        )
    }

    fn done_label(&self) -> String {
        words::notify_done(self.locale)
    }

    fn taken_label(&self) -> String {
        crate::strings::health::dose_taken(self.locale)
    }

    fn rest_over(&self) -> String {
        crate::strings::health::rest_over(self.locale)
    }

    fn skip_label(&self) -> String {
        crate::strings::health::dose_skip(self.locale)
    }

    fn snooze(&self, choice: centraid_core::notify::snooze::Choice) -> String {
        super::snooze::offered(choice)
    }

    fn snooze_more(&self) -> String {
        crate::strings::snooze::more(self.locale)
    }

    fn channel_name(&self) -> String {
        words::notify_channel(self.locale)
    }

    fn backup_channel_name(&self) -> String {
        words::notify_backup_channel(self.locale)
    }
}

/// How many days after an alert sounds its day comes.
fn days_ahead(notice: &Notice, zone: &str, fire_ms: i64) -> Option<i64> {
    let zone = FireZone::named(zone)
        .or_else(|_| FireZone::named("UTC"))
        .ok()?;
    let fire = zone.zoned_parts(fire_ms);
    let sounds = format!("{:04}-{:02}-{:02}", fire.year, fire.month, fire.day);
    let day = civil::epoch_day_of(notice.at.as_deref()?.get(..10)?)?;
    Some(day - civil::epoch_day_of(&sounds)?).filter(|days| *days >= 0)
}

/// An alert's lead as the member reads it, `at_zero` for one with no lead.
pub(super) fn lead(minutes: i64, at_zero: &str) -> String {
    match minutes.unsigned_abs() {
        0 => at_zero.to_owned(),
        n if n % 10_080 == 0 => reminders::alert_weeks_before(Locale::En, n / 10_080),
        n if n % 1440 == 0 => reminders::alert_days_before(Locale::En, n / 1440),
        n if n % 60 == 0 => reminders::alert_hours_before(Locale::En, n / 60),
        n => words::lead_minutes(Locale::En, n),
    }
}

/// The lead of an alert on a day with no time, which counts back from the vault's day alert time.
pub(super) fn day_only_lead(minutes: i64, cycle: HourCycle) -> String {
    let (days, clock) = day_minute(minutes);
    let time = civil::time_for(Locale::En, &clock, cycle);
    match days {
        0 => fill(&words::lead_on_the_day(Locale::En), &[("time", &time)]),
        -1 => fill(&words::lead_the_day_before(Locale::En), &[("time", &time)]),
        days => fill(
            &words::lead_at_time(Locale::En),
            &[("time", &time), ("lead", &lead(days * 1440, ""))],
        ),
    }
}

/// How a reminder's alert reads, on a day with a time or with none.
pub(super) fn task_lead(minutes: i64, day_only: bool, cycle: HourCycle) -> String {
    if day_only {
        day_only_lead(minutes, cycle)
    } else {
        lead(minutes, &reminders::alert_at_due_time(Locale::En))
    }
}

/// The day such an alert sounds, counted from the item's own, and its time.
pub(super) fn day_minute(minutes: i64) -> (i64, String) {
    let at = centraid_vault::alerts::DAY_LEAD_MIN - minutes;
    let clock = at.rem_euclid(1440);
    (
        at.div_euclid(1440),
        format!("{:02}:{:02}", clock / 60, clock % 60),
    )
}

pub(super) fn window_hint(door: &dyn super::door::Door, day: &str) -> Option<String> {
    let window = centraid_core::notify::desired::HORIZON_DAYS;
    let end = door.shift_day(&door.today(), window);
    (day > end.as_str()).then(|| {
        let days = crate::strings::shared::days_count(Locale::En, window as u64);
        fill(&words::notify_window(Locale::En), &[("days", &days)])
    })
}

const ALERT_SETTINGS: &str = "alerts:settings";
const EXACT_SETTINGS: &str = "alerts:exact-settings";

/// The sentence and the Settings key the Alert field carries inside its own card.
pub(super) fn alert_note(b: &mut super::screen::Build<'_>) -> Option<(String, wire::RoomAction)> {
    b.watch(&["alerts"]);
    let facts = b.door.alert_facts();
    if facts.permission == Some(wire::NotificationPermission::NotAsked) {
        return None;
    }
    let line = facts.line(Locale::En)?;
    // Bind the remedy to the warning shown. Permission and channel warnings take
    // precedence over exact timing, even if the phone reports both problems.
    let tag = if facts.permission == Some(wire::NotificationPermission::Granted)
        && !facts.channel_off
        && facts.exact_denied
    {
        EXACT_SETTINGS
    } else {
        ALERT_SETTINGS
    };
    let open = super::blocks::action(
        &mut b.sel,
        "alerts/settings",
        &facts.settings_label(Locale::En),
        "",
        super::selector::Handler::Tag(tag.to_owned()),
    );
    Some((line, open))
}

/// The same line for a page that reads: an item with an alert, and the notification settings.
pub(super) fn alert_off(b: &mut super::screen::Build<'_>) -> Option<wire::RoomBlock> {
    alert_note(b).map(|(line, open)| super::blocks::line(&line, Some(open)))
}

pub(super) fn alert_settings(tag: &str) -> Option<super::screen::Outcome> {
    let system = match tag {
        ALERT_SETTINGS => "notifications",
        EXACT_SETTINGS => "exact_alarms",
        _ => return None,
    };
    Some(super::screen::Outcome::effect(
        "alerts:settled",
        wire::shell_effect::Kind::OpenSettings(wire::ShellOpenSettings {
            system: system.to_owned(),
            ..Default::default()
        }),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const UTC_NOON: i64 = 1_796_212_800_000; // 2026-12-02T12:00:00Z, a Wednesday

    fn notice(kind: &str, at: &str, timing: &str, place: Option<&str>) -> Notice {
        Notice {
            reminder_id: "r".to_owned(),
            entity_id: "e".to_owned(),
            kind: kind.to_owned(),
            title: "Dinner".to_owned(),
            at: Some(at.to_owned()),
            timing: timing.to_owned(),
            what: None,
            note: None,
            place: place.map(str::to_owned),
            crossing: None,
            offset_min: 0,
        }
    }

    fn body(notice: &Notice, fire_ms: i64) -> String {
        Words::alert(&Catalogue::default(), notice, "UTC", fire_ms, false).1
    }

    #[test]
    fn the_day_reads_from_the_day_the_alert_sounds() {
        let at = |day: &str| format!("{day}T09:00:00.000Z");
        let ev = |day: &str| notice("event", &at(day), "zoned", Some("Home"));
        assert_eq!(body(&ev("2026-12-02"), UTC_NOON), "Today at 09:00 · Home");
        assert_eq!(
            body(&ev("2026-12-03"), UTC_NOON),
            "Tomorrow at 09:00 · Home"
        );
        assert_eq!(
            body(&ev("2026-12-08"), UTC_NOON),
            "Tue 8 Dec at 09:00 · Home"
        );
        assert_eq!(
            body(&ev("2026-12-09"), UTC_NOON),
            "Wed 9 Dec at 09:00 · Home"
        );
        assert_eq!(
            body(&ev("2026-12-01"), UTC_NOON),
            "Yesterday at 09:00 · Home"
        );
        // The text is read as of the fire, not as of when it was scheduled.
        assert_eq!(
            body(&ev("2026-12-03"), UTC_NOON + 86_400_000),
            "Today at 09:00 · Home"
        );
        assert_eq!(
            body(&ev("2026-12-03"), UTC_NOON - 3 * 86_400_000),
            "Thu 3 Dec at 09:00 · Home"
        );
    }

    #[test]
    fn a_12_hour_phone_hears_its_notification_and_its_widget_in_12_hour_time() {
        use centraid_core::device::widget::Words as _;
        let catalogue = Catalogue::default();
        let event = notice("event", "2026-12-03T21:05:00.000Z", "zoned", Some("Home"));
        assert_eq!(
            Words::alert(&catalogue, &event, "UTC", UTC_NOON, true).1,
            "Tomorrow at 9:05 PM · Home"
        );
        assert_eq!(catalogue.time(Some("00:00"), true), "12:00 AM");
        assert_eq!(catalogue.time(Some("12:00"), true), "12:00 PM");
        assert_eq!(catalogue.time(Some("21:05"), false), "21:05");
        assert_eq!(catalogue.time(None, true), "All day");
    }

    #[test]
    fn a_place_is_added_only_when_there_is_one() {
        let at = "2026-12-03T09:00:00.000Z";
        assert_eq!(
            body(&notice("event", at, "zoned", None), UTC_NOON),
            "Tomorrow at 09:00"
        );
        assert_eq!(
            body(
                &notice("task", "2026-12-03T09:00", "floating", None),
                UTC_NOON
            ),
            "Tomorrow at 09:00"
        );
    }

    #[test]
    fn an_all_day_item_says_the_day_alone() {
        assert_eq!(
            body(
                &notice("event", "2026-12-03", "all-day", Some("Home")),
                UTC_NOON
            ),
            "Tomorrow · Home"
        );
        assert_eq!(
            body(&notice("task", "2026-12-02", "all-day", None), UTC_NOON),
            "Today"
        );
    }

    #[test]
    fn the_day_is_the_members_not_utc() {
        // 23:30 UTC on the 2nd is already the 3rd in Kolkata.
        let fire = UTC_NOON + 11 * 3_600_000 + 1_800_000;
        let event = notice("event", "2026-12-03T04:30:00.000Z", "zoned", None);
        assert_eq!(
            Words::alert(&Catalogue::default(), &event, "Asia/Kolkata", fire, false).1,
            "Today at 10:00"
        );
    }
}
