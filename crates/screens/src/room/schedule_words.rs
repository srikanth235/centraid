//! How Calendar and Reminders word a due day (main's `kit/schedule/rows.rs`): an overdue day is
//! "Yesterday" or "3 days ago", a day inside its own group says only its time, any other day is
//! relative ("Tomorrow", "Wed 11 March") with its time.

use crate::kit::civil;
use crate::strings::{Locale, reminders as words};

/// A stored RRULE as the words a member reads (`Weekly`, `Monthly, on the 3rd`), never the rule.
#[must_use]
pub fn repeat(locale: Locale, rule: &str) -> String {
    crate::strings::calendar::calendar_repeat_rule(locale, rule)
}

/// [`repeat`], saying so when the next one counts from the day it is done.
#[must_use]
pub fn repeat_from(
    locale: Locale,
    rule: &str,
    anchor: centraid_vault::time::recurrence::RecurrenceAnchor,
) -> String {
    let rule = repeat(locale, rule);
    if anchor == centraid_vault::time::recurrence::RecurrenceAnchor::Completion {
        crate::strings::fill(&words::repeat_counted_from_done(locale), &[("rule", &rule)])
    } else {
        rule
    }
}

#[must_use]
pub fn due_label(
    locale: Locale,
    due_day: &str,
    time: &str,
    today: &str,
    day_in_head: bool,
) -> String {
    if due_day.is_empty() {
        return String::new();
    }
    if due_day < today {
        let days = civil::epoch_day_of(today)
            .zip(civil::epoch_day_of(due_day))
            .map_or(0, |(t, d)| t - d);
        return if days <= 1 {
            civil::short(locale, due_day, today)
        } else {
            words::days_ago(locale, u64::try_from(days).unwrap_or(0))
        };
    }
    if day_in_head {
        return time.to_owned();
    }
    let day = civil::short(locale, due_day, today);
    if time.is_empty() {
        day
    } else if due_day == today {
        time.to_owned()
    } else {
        format!("{day} {time}")
    }
}

/// When a finished reminder was finished: "Completed today", "Completed Tue 3 March".
#[must_use]
pub fn done_label(locale: Locale, day: &str, today: &str) -> String {
    let day = civil::short_in_line(locale, day, today);
    crate::strings::fill(&words::completed_on(locale), &[("day", &day)])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_repeat_reads_as_words_never_the_rule() {
        assert_eq!(repeat(Locale::En, "FREQ=WEEKLY"), "Weekly");
        assert!(!repeat(Locale::En, "FREQ=MONTHLY;BYMONTHDAY=3").contains("FREQ"));
    }

    #[test]
    fn an_overdue_day_counts_back() {
        let today = "2026-11-29";
        assert_eq!(
            due_label(Locale::En, "2026-11-28", "", today, false),
            "Yesterday"
        );
        assert_eq!(
            due_label(Locale::En, "2026-11-26", "09:00", today, false),
            "3 days ago"
        );
        assert_eq!(
            due_label(Locale::En, "2026-11-29", "18:00", today, false),
            "18:00"
        );
        assert_eq!(
            due_label(Locale::En, "2026-11-30", "", today, false),
            "Tomorrow"
        );
        assert_eq!(
            due_label(Locale::En, "2026-11-29", "18:00", today, true),
            "18:00"
        );
    }
}
