//! What a snooze offers, and the three choices this phone keeps on the alert itself.

use centraid_vault::time::recurrence::parse_instant_ms;
use centraid_vault::time::zone::{FireZone, wall_epoch, wall_from_epoch};
use serde_json::{Value, json};

pub const KEY: &str = "settings.snooze";

const MINUTE_MS: i64 = 60_000;
const DAY_MS: i64 = 24 * 60 * MINUTE_MS;
const MORNING_MS: i64 = 9 * 60 * MINUTE_MS;
const EVENING_MS: i64 = 18 * 60 * MINUTE_MS;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    Minutes(u16),
    Evening,
    Tomorrow,
    NextWeek,
}

impl Choice {
    pub const ALL: [Self; 10] = [
        Self::Minutes(5),
        Self::Minutes(10),
        Self::Minutes(15),
        Self::Minutes(30),
        Self::Minutes(60),
        Self::Minutes(120),
        Self::Minutes(180),
        Self::Evening,
        Self::Tomorrow,
        Self::NextWeek,
    ];

    #[must_use]
    pub fn id(self) -> String {
        match self {
            Self::Minutes(minutes) => format!("{minutes}m"),
            Self::Evening => "evening".to_owned(),
            Self::Tomorrow => "tomorrow".to_owned(),
            Self::NextWeek => "next-week".to_owned(),
        }
    }

    #[must_use]
    pub fn of(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|choice| choice.id() == id)
    }

    /// The instant it moves an alert to when chosen at `at_ms`. This evening, chosen once it has
    /// come, is the next one.
    #[must_use]
    pub fn until(self, at_ms: i64, zone: &FireZone) -> Option<i64> {
        let wall = wall_epoch(zone.zoned_parts(at_ms));
        let day = wall.div_euclid(DAY_MS) * DAY_MS;
        let on = match self {
            Self::Minutes(minutes) => return at_ms.checked_add(i64::from(minutes) * MINUTE_MS),
            Self::Evening if wall < day + EVENING_MS => day + EVENING_MS,
            Self::Evening => day + DAY_MS + EVENING_MS,
            Self::Tomorrow => day + DAY_MS + MORNING_MS,
            // The epoch fell on a Thursday, so a Monday is day 4 of its week.
            Self::NextWeek => {
                let since_monday = (day / DAY_MS + 3).rem_euclid(7);
                day + (7 - since_monday) * DAY_MS + MORNING_MS
            }
        };
        parse_instant_ms(&zone.resolve_wall_time_forward(wall_from_epoch(on)).instant)
    }
}

/// The three on the alert, in their order, never the same one twice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Choices([Choice; 3]);

impl Default for Choices {
    fn default() -> Self {
        Self([Choice::Minutes(10), Choice::Minutes(60), Choice::Tomorrow])
    }
}

impl Choices {
    /// What the phone stored, or the three it starts with when nothing readable is there.
    #[must_use]
    pub fn read(stored: Option<&str>) -> Self {
        let read = || {
            let value: Value = serde_json::from_str(stored?).ok()?;
            let ids = value.get("choices")?.as_array()?;
            let found: Vec<Choice> = ids
                .iter()
                .filter_map(|id| Choice::of(id.as_str()?))
                .collect();
            let three: [Choice; 3] = found.try_into().ok()?;
            let [a, b, c] = three;
            (a != b && b != c && a != c).then_some(Self(three))
        };
        read().unwrap_or_default()
    }

    #[must_use]
    pub fn stored(self) -> String {
        json!({ "v": 1, "choices": self.0.map(Choice::id) }).to_string()
    }

    #[must_use]
    pub const fn all(self) -> [Choice; 3] {
        self.0
    }

    /// These with `choice` at `at`. The one that already held it takes what `at` held.
    #[must_use]
    pub fn with(mut self, at: usize, choice: Choice) -> Self {
        let Some(&held) = self.0.get(at) else {
            return self;
        };
        if let Some(other) = self.0.iter().position(|each| *each == choice) {
            self.0[other] = held;
        }
        self.0[at] = choice;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use centraid_vault::clock::format_iso_ms;

    fn until(choice: Choice, zone: &str, at: &str) -> String {
        let zone = FireZone::named(zone).expect("a zone");
        let at = parse_instant_ms(at).expect("an instant");
        format_iso_ms(choice.until(at, &zone).expect("a moment"))
    }

    #[test]
    fn each_choice_lands_on_its_own_moment_in_the_members_zone() {
        let at = "2026-11-04T03:30:00.000Z";
        let zone = "Asia/Kolkata";
        assert_eq!(
            until(Choice::Minutes(10), zone, at),
            "2026-11-04T03:40:00.000Z"
        );
        assert_eq!(
            until(Choice::Minutes(180), zone, at),
            "2026-11-04T06:30:00.000Z"
        );
        assert_eq!(until(Choice::Evening, zone, at), "2026-11-04T12:30:00.000Z");
        assert_eq!(
            until(Choice::Tomorrow, zone, at),
            "2026-11-05T03:30:00.000Z"
        );
        assert_eq!(
            until(Choice::NextWeek, zone, at),
            "2026-11-09T03:30:00.000Z"
        );
    }

    #[test]
    fn this_evening_once_past_is_tomorrows_and_next_week_from_a_monday_is_a_week_on() {
        assert_eq!(
            until(Choice::Evening, "Etc/UTC", "2026-11-04T18:00:00.000Z"),
            "2026-11-05T18:00:00.000Z"
        );
        assert_eq!(
            until(Choice::NextWeek, "Etc/UTC", "2026-11-09T08:00:00.000Z"),
            "2026-11-16T09:00:00.000Z"
        );
        assert_eq!(
            until(Choice::NextWeek, "Etc/UTC", "2026-11-08T23:00:00.000Z"),
            "2026-11-09T09:00:00.000Z"
        );
    }

    #[test]
    fn tomorrow_morning_is_nine_on_the_clock_across_a_clock_change() {
        assert_eq!(
            until(
                Choice::Tomorrow,
                "Europe/London",
                "2026-10-24T20:00:00.000Z"
            ),
            "2026-10-25T09:00:00.000Z"
        );
    }

    #[test]
    fn the_three_are_kept_and_a_choice_moved_onto_another_swaps_with_it() {
        let choices = Choices::default().with(0, Choice::Minutes(30));
        assert_eq!(Choices::read(Some(&choices.stored())), choices);
        let swapped = choices.with(1, Choice::Minutes(30));
        assert_eq!(
            swapped.all(),
            [Choice::Minutes(60), Choice::Minutes(30), Choice::Tomorrow]
        );
        for bad in [
            "",
            "{}",
            r#"{"v":1,"choices":["10m","10m","1h"]}"#,
            r#"{"v":1,"choices":["10m"]}"#,
        ] {
            assert_eq!(Choices::read(Some(bad)), Choices::default(), "{bad}");
        }
        assert!(Choice::ALL.iter().all(|c| Choice::of(&c.id()) == Some(*c)));
    }
}
