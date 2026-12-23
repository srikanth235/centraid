//! Localized words used by the core notification scheduler.

use centraid_api_proto::core_v1 as wire;
use centraid_core::notify::Words;
use centraid_vault::alerts::Notice;
use centraid_vault::time::recurrence::parse_instant_ms;
use centraid_vault::time::zone::FireZone;

use crate::kit::civil::{self, HourCycle};
use crate::strings::{Locale, fill, room as words};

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
        let day_text = self.relative_day(&day, &fire_day);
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

    fn relative_day(&self, day: &str, from: &str) -> String {
        let apart = civil::epoch_day_of(day)
            .zip(civil::epoch_day_of(from))
            .map(|(day, from)| day - from);
        match apart {
            Some(0) => crate::strings::shared::today(self.locale),
            Some(1) => crate::strings::shared::tomorrow(self.locale),
            Some(2..=6) => self.weekday_full(day),
            _ => civil::short_date(self.locale, day),
        }
    }

    fn weekday_full(&self, day: &str) -> String {
        use crate::strings::shared as s;
        match civil::iso_weekday_of(day) {
            Some(1) => s::weekday_full_mon(self.locale),
            Some(2) => s::weekday_full_tue(self.locale),
            Some(3) => s::weekday_full_wed(self.locale),
            Some(4) => s::weekday_full_thu(self.locale),
            Some(5) => s::weekday_full_fri(self.locale),
            Some(6) => s::weekday_full_sat(self.locale),
            Some(7) => s::weekday_full_sun(self.locale),
            _ => civil::short_date(self.locale, day),
        }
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
            "event" | "task" => when,
            _ => match notice.what.as_deref() {
                Some("birthday") => words::notify_birthday(self.locale),
                Some("anniversary") => words::notify_anniversary(self.locale),
                Some(label) if !label.is_empty() => label.to_owned(),
                _ => words::notify_date(self.locale),
            },
        };
        (title, body)
    }

    fn private(&self, kind: &str) -> (String, String) {
        let title = match kind {
            "event" => words::notify_private_event(self.locale),
            "task" => words::notify_private_task(self.locale),
            _ => words::notify_private_date(self.locale),
        };
        (title, words::notify_private_body(self.locale))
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

    fn snooze_label(&self) -> String {
        words::notify_snooze(self.locale)
    }

    fn channel_name(&self) -> String {
        words::notify_channel(self.locale)
    }

    fn backup_channel_name(&self) -> String {
        words::notify_backup_channel(self.locale)
    }
}

const ALERT_SETTINGS: &str = "alerts:settings";

/// The sentence and the Settings key the Alert field carries inside its own card.
pub(super) fn alert_note(b: &mut super::screen::Build<'_>) -> Option<(String, wire::RoomAction)> {
    b.watch(&["alerts"]);
    let facts = b.door.alert_facts();
    if facts.permission == Some(wire::NotificationPermission::NotAsked) {
        return None;
    }
    let line = facts.line(Locale::En)?;
    let open = super::blocks::action(
        &mut b.sel,
        "alerts/settings",
        &facts.settings_label(Locale::En),
        "",
        super::selector::Handler::Tag(ALERT_SETTINGS.to_owned()),
    );
    Some((line, open))
}

/// The same line for a page that reads: an item with an alert, and the notification settings.
pub(super) fn alert_off(b: &mut super::screen::Build<'_>) -> Option<wire::RoomBlock> {
    alert_note(b).map(|(line, open)| super::blocks::line(&line, Some(open)))
}

pub(super) fn alert_settings(tag: &str) -> Option<super::screen::Outcome> {
    (tag == ALERT_SETTINGS).then(|| {
        super::screen::Outcome::effect(
            "alerts:settled",
            wire::shell_effect::Kind::OpenSettings(wire::ShellOpenSettings {
                system: "notifications".to_owned(),
            }),
        )
    })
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
            place: place.map(str::to_owned),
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
        assert_eq!(body(&ev("2026-12-08"), UTC_NOON), "Tuesday at 09:00 · Home");
        assert_eq!(body(&ev("2026-12-09"), UTC_NOON), "9 Dec at 09:00 · Home");
        assert_eq!(body(&ev("2026-12-01"), UTC_NOON), "1 Dec at 09:00 · Home");
        // The text is read as of the fire, not as of when it was scheduled.
        assert_eq!(
            body(&ev("2026-12-03"), UTC_NOON + 86_400_000),
            "Today at 09:00 · Home"
        );
        assert_eq!(
            body(&ev("2026-12-03"), UTC_NOON - 3 * 86_400_000),
            "Thursday at 09:00 · Home"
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
