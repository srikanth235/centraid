//! What an answer says about a record after its title: its dates, state and amount in plain words.
//! The model reads the stored facts; a member reads these.

use centraid_domain::civil::{civil_day, civil_minute, shift_day};
use centraid_vault::time::recurrence::parse_instant_ms;
use centraid_vault::time::zone::{FireZone, parse_wall_iso, wall_weekday};

use crate::words;

pub(super) struct Said {
    zone: FireZone,
    today: String,
    twelve: bool,
}

impl Said {
    pub(super) fn new(tz: &str, twelve: bool, now_ms: i64) -> Option<Self> {
        let zone = FireZone::named(if tz.is_empty() { "UTC" } else { tz })
            .or_else(|_| FireZone::named("UTC"))
            .ok()?;
        let today = civil_day(zone.zoned_parts(now_ms));
        Some(Self {
            zone,
            today,
            twelve,
        })
    }

    pub(super) fn of(&self, kind: &str, facts: &str) -> String {
        let (first, rest) = facts.split_once(' ').unwrap_or((facts, ""));
        let mut parts: Vec<String> = Vec::new();
        let rest = match kind {
            "task" => {
                let (due, about) = rest.split_once(' ').unwrap_or((rest, ""));
                let when = self.when(due);
                let about = if when.is_some() { about } else { rest };
                match (first, when) {
                    ("open", Some(when)) => parts.push(words::said_due(&when)),
                    ("open", None) => {}
                    (state, _) => parts.push(state.to_owned()),
                }
                about
            }
            "event" => {
                parts.extend(self.when(first));
                let (state, about) = rest.split_once(' ').unwrap_or((rest, ""));
                if state != "confirmed" {
                    parts.push(state.to_owned());
                }
                match about.strip_prefix("· recurring") {
                    Some(about) => {
                        parts.push(words::said_repeats().to_owned());
                        about
                    }
                    None => about,
                }
            }
            "transaction" => {
                let Some((amount, day)) = amount(facts) else {
                    return facts.to_owned();
                };
                parts.push(amount);
                parts.extend(self.when(day));
                ""
            }
            "photo" => {
                parts.extend(facts.split_once(" · ").and_then(|(_, at)| self.when(at)));
                ""
            }
            "workout" => {
                parts.extend(self.when(first));
                let seconds = rest.trim_start_matches("· ").trim_end_matches(" seconds");
                if let Some(minutes) = seconds.parse::<i64>().ok().filter(|s| *s >= 60) {
                    parts.push(words::said_minutes(minutes / 60));
                }
                ""
            }
            _ => facts,
        };
        if !rest.trim().is_empty() {
            parts.push(rest.trim().to_owned());
        }
        parts.join(", ")
    }

    /// `today at 10:00`, `yesterday`, `Wed 9 Dec`; none when `at` is not a day or an instant.
    fn when(&self, at: &str) -> Option<String> {
        let local = if at.len() > 10 && at.bytes().all(|b| b.is_ascii_digit()) {
            civil_minute(self.zone.zoned_parts(at.parse().ok()?))
        } else if at.ends_with('Z') {
            civil_minute(self.zone.zoned_parts(parse_instant_ms(at)?))
        } else {
            parse_wall_iso(at)?;
            at.to_owned()
        };
        let day = local.get(..10)?;
        let said = if day == self.today {
            words::said_today().to_owned()
        } else if shift_day(&self.today, 1).as_deref() == Some(day) {
            words::said_tomorrow().to_owned()
        } else if shift_day(&self.today, -1).as_deref() == Some(day) {
            words::said_yesterday().to_owned()
        } else {
            let wall = parse_wall_iso(day)?;
            let weekday = words::said_weekday(usize::try_from(wall_weekday(wall)).ok()?)?;
            let month = words::said_month(day.get(5..7)?.parse().ok()?)?;
            let dated = format!(
                "{weekday} {} {month}",
                day.get(8..)?.trim_start_matches('0')
            );
            if day.get(..4) == self.today.get(..4) {
                dated
            } else {
                format!("{dated} {}", day.get(..4)?)
            }
        };
        Some(match local.get(11..16) {
            Some(time) => words::said_at(&said, &words::clock(time, self.twelve)),
            None => said,
        })
    }
}

fn amount(facts: &str) -> Option<(String, &str)> {
    let (money, day) = facts.split_once(" · ")?;
    let (minor, code) = money.split_once(" minor units ")?;
    let exponent = u32::from(centraid_domain::money::minor_units(code));
    let amount = centraid_domain::money::Amount::new(minor.parse().ok()?, code, exponent);
    Some((centraid_domain::money::format(&amount, "en"), day))
}

#[cfg(test)]
mod tests {
    use super::Said;

    #[test]
    fn an_answer_says_dates_states_and_amounts_in_plain_words() {
        let now = centraid_vault::clock::parse_iso_ms("2026-12-13T06:00:00.000Z").unwrap();
        let said = Said::new("Asia/Kolkata", false, now).unwrap();
        for (kind, facts, words) in [
            ("task", "open 2026-12-13T10:00 ", "due today at 10:00"),
            ("task", "open 2026-12-12", "due yesterday"),
            (
                "task",
                "open 2026-12-13T20:30:00.000Z",
                "due tomorrow at 02:00",
            ),
            (
                "task",
                "open 2026-12-09 two bags",
                "due Wed 9 Dec, two bags",
            ),
            ("task", "open  two bags", "two bags"),
            ("task", "open", ""),
            ("task", "done 2025-01-02", "done"),
            ("event", "2025-01-02 confirmed", "Thu 2 Jan 2025"),
            (
                "event",
                "2026-12-13T14:00 tentative · recurring bring slides",
                "today at 14:00, tentative, repeats, bring slides",
            ),
            (
                "transaction",
                "-2400 minor units USD · 2026-12-08",
                "-$24.00, Tue 8 Dec",
            ),
            ("photo", "image/jpeg", ""),
            ("photo", "image/jpeg · 1797061680000", "yesterday at 13:18"),
            (
                "workout",
                "1797061680000 · 1830 seconds",
                "yesterday at 13:18, 30 min",
            ),
            ("note", "Milk 2026-12-13", "Milk 2026-12-13"),
        ] {
            assert_eq!(said.of(kind, facts), words, "{kind}: {facts}");
        }
    }
}
