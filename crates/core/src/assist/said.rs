//! What an answer says about a record after its title: its dates, state and amount in plain words.
//! The model reads the stored facts; a member reads these.

use centraid_domain::civil::{civil_day, civil_minute, shift_day};
use centraid_vault::time::recurrence::parse_instant_ms;
use centraid_vault::time::zone::{FireZone, parse_wall_iso, wall_weekday};

use crate::words;

pub(super) struct Said {
    zone: FireZone,
    pub(super) today: String,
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
                let (starts, ends) = first
                    .split_once('–')
                    .map_or((first, None), |(s, e)| (s, Some(e)));
                parts.extend(self.event_span(starts, ends));
                let (state, about) = rest.split_once(' ').unwrap_or((rest, ""));
                if state != "confirmed" && !state.is_empty() {
                    parts.push(state.to_owned());
                }
                let about = match about.strip_prefix("· recurring") {
                    Some(about) => {
                        parts.push(words::said_repeats().to_owned());
                        about
                    }
                    None => about,
                };
                for seg in about.split(" · ") {
                    let trimmed = seg.trim().trim_start_matches('·').trim();
                    if !trimmed.is_empty() {
                        parts.push(trimmed.to_owned());
                    }
                }
                ""
            }
            "transaction" => {
                let Some((amount, day)) = amount(facts) else {
                    return facts.to_owned();
                };
                parts.push(amount);
                parts.extend(self.when(day));
                ""
            }
            "budget" => {
                let Some((amount, month)) = amount(facts) else {
                    return facts.to_owned();
                };
                parts.push(amount);
                if let Some((year, num_str)) = month.trim().split_once('-')
                    && let Ok(num) = num_str.parse::<usize>()
                    && let Some(month_name) = words::said_month(num)
                {
                    parts.push(format!("{month_name} {year}"));
                } else if !month.trim().is_empty() {
                    parts.push(month.trim().to_owned());
                }
                ""
            }
            "document" => match facts.trim() {
                "application/pdf" => return "PDF".to_owned(),
                "image/jpeg" => return "JPEG".to_owned(),
                "image/png" => return "PNG".to_owned(),
                "text/plain" => return "Text".to_owned(),
                "text/markdown" => return "Markdown".to_owned(),
                "application/vnd.openxmlformats-officedocument.wordprocessingml.document" => {
                    return "Word document".to_owned();
                }
                other => other,
            },
            "photo" => {
                parts.extend(facts.split_once(" · ").and_then(|(_, at)| self.when(at)));
                ""
            }
            "workout" => {
                parts.extend(self.when(first));
                for seg in rest.split(" · ") {
                    let s = seg.trim().trim_start_matches("· ").trim();
                    if let Some(secs) = s.strip_suffix(" seconds") {
                        if let Some(minutes) = secs.parse::<i64>().ok().filter(|v| *v >= 60) {
                            parts.push(words::said_minutes(minutes / 60));
                        }
                    } else if let Some(meters_raw) = s.strip_suffix(" m") {
                        if let Ok(m) = meters_raw.parse::<f64>()
                            && m > 0.0
                        {
                            if m >= 1000.0 {
                                let km = format!("{:.1}", m / 1000.0);
                                let km = km.strip_suffix(".0").unwrap_or(&km);
                                parts.push(format!("{km} km"));
                            } else {
                                parts.push(format!("{} m", m.round() as i64));
                            }
                        }
                    } else if let Some(kcal_raw) = s.strip_suffix(" kcal")
                        && let Ok(k) = kcal_raw.parse::<f64>()
                        && k > 0.0
                    {
                        parts.push(format!("{} kcal", k.round() as i64));
                    }
                }
                ""
            }
            "person" => {
                let mut out = Vec::new();
                let mut saw_last_contact = false;
                let mut prev_word = "";
                for token in facts.split_whitespace() {
                    let clean =
                        token.trim_matches(|c: char| matches!(c, ',' | '.' | ';' | '(' | ')'));
                    let is_contact_label = prev_word == "last" && clean.starts_with("contact:");
                    if is_contact_label {
                        saw_last_contact = true;
                    }
                    if clean.len() == 10
                        && clean.as_bytes()[4] == b'-'
                        && clean.as_bytes()[7] == b'-'
                        && let Some(formatted) = Self::human_iso_date(clean)
                    {
                        out.push(token.replace(clean, &formatted));
                        if saw_last_contact {
                            if let Some(days) = self.days_ago(clean)
                                && days >= 2
                            {
                                out.push(format!("({days} days ago)"));
                            }
                            saw_last_contact = false;
                        }
                    } else if clean.len() >= 10
                        && clean.bytes().all(|b| b.is_ascii_digit())
                        && let Some(formatted) = self.when(clean)
                    {
                        out.push(token.replace(clean, &formatted));
                        if saw_last_contact {
                            if let Some(local) = self.local_iso(clean)
                                && let Some(day) = local.get(..10)
                                && let Some(days) = self.days_ago(day)
                                && days >= 2
                            {
                                out.push(format!("({days} days ago)"));
                            }
                            saw_last_contact = false;
                        }
                    } else {
                        out.push(token.to_owned());
                    }
                    prev_word = clean;
                }
                return out.join(" ");
            }
            _ => facts,
        };
        if !rest.trim().is_empty() {
            parts.push(rest.trim().to_owned());
        }
        parts.join(", ")
    }

    pub(super) fn human_iso_date(day: &str) -> Option<String> {
        let year: u16 = day.get(0..4)?.parse().ok()?;
        let month: u8 = day.get(5..7)?.parse().ok()?;
        let d: u8 = day.get(8..10)?.parse().ok()?;
        const MONTHS: [&str; 12] = [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ];
        let mon = *MONTHS.get(usize::from(month.checked_sub(1)?))?;
        Some(format!("{d} {mon} {year}"))
    }

    pub(super) fn days_ago(&self, day: &str) -> Option<i64> {
        let civil_days = |s: &str| -> Option<i64> {
            let y: i64 = s.get(0..4)?.parse().ok()?;
            let m: i64 = s.get(5..7)?.parse().ok()?;
            let d: i64 = s.get(8..10)?.parse().ok()?;
            let y = y - i64::from(m <= 2);
            let era = if y >= 0 { y } else { y - 399 } / 400;
            let yoe = y - era * 400;
            let mp = m + if m > 2 { -3 } else { 9 };
            let doy = (153 * mp + 2) / 5 + d - 1;
            let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
            Some(era * 146_097 + doe - 719_468)
        };
        let today = civil_days(&self.today)?;
        let then = civil_days(day)?;
        let diff = today - then;
        (diff >= 0).then_some(diff)
    }

    /// `today at 10:00`, `yesterday`, `Wed 9 Dec`; none when `at` is not a day or an instant.
    pub(super) fn when(&self, at: &str) -> Option<String> {
        let local = self.local_iso(at)?;
        let day = local.get(..10)?;
        let said = self.day_label(day)?;
        Some(match local.get(11..16) {
            Some("00:00") => said,
            Some(time) => words::said_at(&said, &words::clock(time, self.twelve)),
            None => said,
        })
    }

    /// Formats a start (and optional end) timestamp using a single day label when both share a day.
    pub(super) fn event_span(&self, starts: &str, ends: Option<&str>) -> Option<String> {
        let Some(end_raw) = ends.map(str::trim).filter(|s| !s.is_empty()) else {
            return self.when(starts);
        };
        let s_local = self.local_iso(starts)?;
        let e_local = self.local_iso(end_raw)?;
        if s_local == e_local {
            return self.when(starts);
        }
        if s_local.get(..10) == e_local.get(..10)
            && let (Some(s_t), Some(e_t)) = (s_local.get(11..16), e_local.get(11..16))
        {
            let day = self.day_label(s_local.get(..10)?)?;
            return Some(format!(
                "{day} {}–{}",
                words::clock(s_t, self.twelve),
                words::clock(e_t, self.twelve)
            ));
        }
        Some(format!("{} – {}", self.when(starts)?, self.when(end_raw)?))
    }

    pub(super) fn local_iso(&self, at: &str) -> Option<String> {
        if at.len() > 10 && at.bytes().all(|b| b.is_ascii_digit()) {
            Some(civil_minute(self.zone.zoned_parts(at.parse().ok()?)))
        } else if at.ends_with('Z') {
            Some(civil_minute(self.zone.zoned_parts(parse_instant_ms(at)?)))
        } else {
            parse_wall_iso(at)?;
            Some(at.to_owned())
        }
    }

    pub(super) fn day_label(&self, day: &str) -> Option<String> {
        if day == self.today {
            Some(words::said_today().to_owned())
        } else if shift_day(&self.today, 1).as_deref() == Some(day) {
            Some(words::said_tomorrow().to_owned())
        } else if shift_day(&self.today, -1).as_deref() == Some(day) {
            Some(words::said_yesterday().to_owned())
        } else {
            let wall = parse_wall_iso(day)?;
            let weekday = words::said_weekday(usize::try_from(wall_weekday(wall)).ok()?)?;
            let month = words::said_month(day.get(5..7)?.parse().ok()?)?;
            let dated = format!(
                "{weekday} {} {month}",
                day.get(8..)?.trim_start_matches('0')
            );
            Some(if day.get(..4) == self.today.get(..4) {
                dated
            } else {
                format!("{dated} {}", day.get(..4)?)
            })
        }
    }

    pub(super) fn human_rule(rule: &str) -> Option<String> {
        let trimmed = rule.trim().trim_start_matches("RRULE:");
        if trimmed.is_empty() {
            return None;
        }
        let mut freq = "";
        let mut interval = 1i64;
        let mut byday = Vec::new();
        for part in trimmed.split(';') {
            let Some((k, v)) = part.split_once('=') else {
                continue;
            };
            match k.to_ascii_uppercase().as_str() {
                "FREQ" => freq = v,
                "INTERVAL" => interval = v.parse().unwrap_or(1).max(1),
                "BYDAY" => {
                    for day in v.split(',') {
                        let mapped = match day.trim() {
                            "MO" => "Mon",
                            "TU" => "Tue",
                            "WE" => "Wed",
                            "TH" => "Thu",
                            "FR" => "Fri",
                            "SA" => "Sat",
                            "SU" => "Sun",
                            other if !other.is_empty() => other,
                            _ => continue,
                        };
                        byday.push(mapped);
                    }
                }
                _ => {}
            }
        }
        let base = match freq.to_ascii_uppercase().as_str() {
            "DAILY" => {
                if interval == 1 {
                    "Repeats daily".to_owned()
                } else {
                    format!("Repeats every {interval} days")
                }
            }
            "WEEKLY" => {
                if interval == 1 {
                    "Repeats weekly".to_owned()
                } else {
                    format!("Repeats every {interval} weeks")
                }
            }
            "MONTHLY" => {
                if interval == 1 {
                    "Repeats monthly".to_owned()
                } else {
                    format!("Repeats every {interval} months")
                }
            }
            "YEARLY" => {
                if interval == 1 {
                    "Repeats yearly".to_owned()
                } else {
                    format!("Repeats every {interval} years")
                }
            }
            _ => "Repeats".to_owned(),
        };
        if byday.is_empty() {
            Some(base)
        } else {
            Some(format!("{base} on {}", byday.join(", ")))
        }
    }

    pub(super) fn human_duration_s(seconds: i64) -> Option<String> {
        if seconds <= 0 {
            return None;
        }
        if seconds < 60 {
            return Some(format!("{seconds} sec"));
        }
        let mins = seconds / 60;
        if mins < 60 {
            return Some(words::said_minutes(mins));
        }
        let hrs = mins / 60;
        let rem = mins % 60;
        if rem == 0 {
            Some(format!("{hrs} hr"))
        } else {
            Some(format!("{hrs} hr {rem} min"))
        }
    }

    pub(super) fn human_metric_title(metric: &str) -> String {
        match metric {
            "steps" => "Steps".to_owned(),
            "sleep_min" => "Sleep".to_owned(),
            "resting_hr_bpm" => "Resting heart rate".to_owned(),
            "active_energy_kcal" => "Active calories".to_owned(),
            "weight_kg" => "Weight".to_owned(),
            "sleep_core_min" => "Core sleep".to_owned(),
            "sleep_deep_min" => "Deep sleep".to_owned(),
            "sleep_rem_min" => "REM sleep".to_owned(),
            "sleep_awake_min" => "Time awake".to_owned(),
            "sleep_in_bed_min" => "Time in bed".to_owned(),
            "basal_energy_kcal" => "Resting calories".to_owned(),
            "exercise_min" => "Exercise".to_owned(),
            "stand_hours" => "Standing".to_owned(),
            "flights_climbed" => "Flights climbed".to_owned(),
            "distance_walk_run_m" => "Walking and running distance".to_owned(),
            "lowest_hr_bpm" => "Lowest heart rate".to_owned(),
            "highest_hr_bpm" => "Highest heart rate".to_owned(),
            "water_total_ml" => "Water".to_owned(),
            other => {
                let spaced = other.replace('_', " ");
                let mut chars = spaced.chars();
                match chars.next() {
                    Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                    None => String::new(),
                }
            }
        }
    }

    pub(super) fn format_number_clean(v: f64) -> String {
        if !v.is_finite() {
            return String::new();
        }
        let neg = v < 0.0;
        let abs = v.abs();
        let rounded_int = abs.round();
        let formatted = if (abs - rounded_int).abs() < 1e-6 {
            comma_int(rounded_int as u64)
        } else {
            let s = format!("{abs:.2}");
            let trimmed = s.trim_end_matches('0').trim_end_matches('.');
            if let Some((int_part, frac_part)) = trimmed.split_once('.') {
                let grouped = int_part
                    .parse::<u64>()
                    .map(comma_int)
                    .unwrap_or_else(|_| int_part.to_owned());
                format!("{grouped}.{frac_part}")
            } else {
                trimmed
                    .parse::<u64>()
                    .map(comma_int)
                    .unwrap_or_else(|_| trimmed.to_owned())
            }
        };
        if neg && formatted != "0" {
            format!("-{formatted}")
        } else {
            formatted
        }
    }

    pub(super) fn figure(metric: &str, v: f64) -> String {
        match centraid_domain::chat::chat_metric(metric) {
            Some(spec) if spec.unit == "min" => Self::human_duration_s((v * 60.0).round() as i64)
                .unwrap_or_else(|| "0 min".to_owned()),
            Some(spec) => format!("{} {}", Self::format_number_clean(v), spec.display_unit()),
            None => Self::format_number_clean(v),
        }
    }

    pub(super) fn daily_figure(&self, metric: &str, facts: &str) -> String {
        let (day, raw_val) = facts.split_once(" · ").unwrap_or((facts, ""));
        let val_str = raw_val
            .trim()
            .parse::<f64>()
            .ok()
            .map(|v| Self::figure(metric, v));
        let mut parts = Vec::new();
        if let Some(v) = val_str
            && !v.is_empty()
        {
            parts.push(v);
        }
        parts.extend(self.when(day));
        if parts.is_empty() {
            facts.to_owned()
        } else {
            parts.join(", ")
        }
    }
}

fn comma_int(mut n: u64) -> String {
    if n == 0 {
        return "0".to_owned();
    }
    let mut groups = Vec::new();
    while n > 0 {
        if n >= 1000 {
            groups.push(format!("{:03}", n % 1000));
        } else {
            groups.push((n % 1000).to_string());
        }
        n /= 1000;
    }
    groups.reverse();
    groups.join(",")
}

pub(super) fn money_subtitle(stored: &str) -> String {
    amount(stored).map_or_else(String::new, |(money, day)| format!("{money} · {day}"))
}

fn amount(facts: &str) -> Option<(String, &str)> {
    let (minor, code, day) = centraid_domain::chat_query::money_fact(facts)?;
    let exponent = u32::from(centraid_domain::money::minor_units(code));
    let amount = centraid_domain::money::Amount::new(minor, code, exponent);
    Some((centraid_domain::money::format(&amount, "en"), day))
}

#[cfg(test)]
mod tests {
    use super::Said;

    #[test]
    fn money_subtitles_use_the_currency_and_never_echo_storage_values() {
        assert_eq!(
            super::money_subtitle("-2400 minor units USD · 2026-12-08"),
            "-$24.00 · 2026-12-08"
        );
        assert_eq!(
            super::money_subtitle("1400000 minor units INR · 2026-12"),
            "₹14,000.00 · 2026-12"
        );
        assert!(super::money_subtitle("2400 minor units").is_empty());
    }

    #[test]
    fn answers_use_the_phone_clock_for_single_times_and_event_ranges() {
        let now = centraid_vault::clock::parse_iso_ms("2026-12-13T06:00:00.000Z").unwrap();
        for (twelve, time, span) in [
            (false, "today at 13:30", "today 11:00–13:30"),
            (true, "today at 1:30 PM", "today 11:00 AM–1:30 PM"),
        ] {
            let said = Said::new("UTC", twelve, now).unwrap();
            let end = "2026-12-13T13:30";
            assert_eq!(said.when(end).as_deref(), Some(time));
            assert_eq!(
                said.event_span("2026-12-13T11:00", Some(end)).as_deref(),
                Some(span)
            );
        }
    }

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
                "event",
                "2026-12-13T11:15–2026-12-13T12:30 confirmed · Café Lume",
                "today 11:15–12:30, Café Lume",
            ),
            (
                "transaction",
                "-2400 minor units USD · 2026-12-08",
                "-$24.00, Tue 8 Dec",
            ),
            (
                "budget",
                "1400000 minor units INR · 2026-12",
                "₹14,000.00, Dec 2026",
            ),
            ("document", "application/pdf", "PDF"),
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

    #[test]
    fn event_span_rules_and_durations_format_in_plain_words() {
        let now = centraid_vault::clock::parse_iso_ms("2026-12-15T06:00:00.000Z").unwrap();
        let said = Said::new("Asia/Kolkata", false, now).unwrap();
        assert_eq!(
            said.event_span("2026-12-15T11:15", Some("2026-12-15T12:30")),
            Some("today 11:15–12:30".to_owned())
        );
        assert_eq!(
            said.event_span("2026-12-18T15:00", Some("2026-12-18T16:00")),
            Some("Fri 18 Dec 15:00–16:00".to_owned())
        );
        assert_eq!(
            said.event_span("2026-12-15", Some("2026-12-15")),
            Some("today".to_owned())
        );
        assert_eq!(
            Said::human_rule("FREQ=WEEKLY;BYDAY=MO"),
            Some("Repeats weekly on Mon".to_owned())
        );
        assert_eq!(Said::human_duration_s(1800), Some("30 min".to_owned()));
        assert_eq!(Said::human_duration_s(4500), Some("1 hr 15 min".to_owned()));
        assert_eq!(Said::human_metric_title("sleep_min"), "Sleep");
        assert_eq!(
            Said::human_metric_title("resting_hr_bpm"),
            "Resting heart rate"
        );
        assert_eq!(Said::format_number_clean(4300.0), "4,300");
        assert_eq!(
            said.daily_figure("sleep_min", "2026-12-15 · 435.0"),
            "7 hr 15 min, today"
        );
        assert_eq!(
            said.daily_figure("steps", "2026-12-15 · 4300.0"),
            "4,300 steps, today"
        );
        assert_eq!(
            said.of(
                "workout",
                "1797061680000 · 1830 seconds · 5300 m · 410 kcal"
            ),
            "Sat 12 Dec at 13:18, 30 min, 5.3 km, 410 kcal"
        );
        assert_eq!(
            said.of("person", "Friend · last contact: 2026-12-05"),
            "Friend · last contact: 5 Dec 2026 (10 days ago)"
        );
    }
}
