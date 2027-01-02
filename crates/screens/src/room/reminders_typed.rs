//! The one reader of what a reminder's line says after its title: a trailing day, time or repeat
//! ("Gym every Monday 7am"). Quick add and the form's title read through it; words carried from
//! Home's Add stay as typed.

use centraid_api_proto::core_v1 as wire;
use centraid_domain::civil::shift_day;
use centraid_vault::time::recurrence::{RecurrenceAnchor, first_day};
use centraid_vault::time::rrule;

use super::blocks;
use super::form;
use super::reminders_staged::split_tags;
use super::screen::Build;
use super::selector::Handler;
use crate::kit::civil;
use crate::strings::{Locale, fill, reminders as words};

const EN: Locale = Locale::En;
const KEEP: &str = "typed:keep:";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Day,
    Time,
    Repeat,
}

pub(super) struct Part {
    pub kind: Kind,
    /// The words it was read from.
    pub phrase: String,
}

pub(super) struct TypedWhen {
    /// The line without the words read from it.
    pub words: String,
    /// The day named, or the first one the repeat lands on.
    pub date: Option<String>,
    pub time: Option<String>,
    /// The time named has gone by today, or is now.
    pub passed: bool,
    pub rule: Option<String>,
    /// What was read, in the order it was typed.
    pub parts: Vec<Part>,
}

impl TypedWhen {
    /// The due it says: the day it names, else the one `picked`. A time with neither is the next one
    /// to come.
    pub fn due(&self, picked: Option<&str>, today: &str) -> Option<String> {
        let Some(time) = &self.time else {
            return self.date.clone();
        };
        let day = self.date.as_deref().or(picked).map(str::to_owned);
        let day = day.or_else(|| shift_day(today, i64::from(self.passed)))?;
        Some(format!("{day}T{time}"))
    }

    pub fn phrase(&self, wanted: Kind) -> Option<&str> {
        self.parts
            .iter()
            .find(|part| part.kind == wanted)
            .map(|part| part.phrase.as_str())
    }
}

/// Reads a reminder's line at the wall time `now`, leaving each phrase in `kept` as it stands. A line
/// that is nothing but a day or a repeat is a title.
pub(super) fn read_when(line: &str, now: &str, kept: &[String]) -> TypedWhen {
    let read = read(line, now, kept, true);
    if read.words.is_empty() || read.parts.is_empty() {
        return TypedWhen {
            words: line.trim().to_owned(),
            date: None,
            time: None,
            passed: false,
            rule: None,
            parts: Vec::new(),
        };
    }
    read
}

/// The day and time of a line that names no repeat.
pub(super) fn read_day(line: &str, now: &str) -> TypedWhen {
    read(line, now, &[], false)
}

/// Every phrase a saved title would have read from it. The member kept them as words.
pub(super) fn phrases_in(title: &str, now: &str) -> Vec<String> {
    let mut kept = Vec::new();
    loop {
        let read = read_when(title, now, &kept);
        if read.parts.is_empty() {
            return kept;
        }
        kept.extend(read.parts.into_iter().map(|part| part.phrase));
    }
}

fn read(line: &str, now: &str, kept: &[String], repeats: bool) -> TypedWhen {
    let today = now.get(..10).unwrap_or(now);
    let tokens: Vec<&str> = line.split_whitespace().collect();
    let mut title = Vec::new();
    let mut parts = Vec::new();
    let (mut date, mut time, mut rule) = (None, None, None);
    let mut end = tokens.len();
    loop {
        let open = &tokens[..end];
        let taken = if let Some(count) = kept.iter().find_map(|phrase| ends_with(open, phrase)) {
            title.splice(0..0, open[end - count..].iter().copied());
            end -= count;
            continue;
        } else if time.is_none()
            && let Some((at, count)) = trailing_time(open)
        {
            time = Some(at);
            (Kind::Time, count)
        } else if date.is_none()
            && rule.is_none()
            && repeats
            && let Some((every, count)) = trailing_repeat(open)
        {
            rule = Some(every);
            (Kind::Repeat, count)
        } else if date.is_none()
            && rule.is_none()
            && let Some((day, count)) = trailing_day(open, today)
        {
            date = Some(day);
            (Kind::Day, count)
        } else {
            break;
        };
        let (kind, count) = taken;
        end -= count;
        parts.insert(
            0,
            Part {
                kind,
                phrase: tokens[end..end + count].join(" "),
            },
        );
    }
    title.splice(0..0, tokens[..end].iter().copied());
    let passed = time
        .as_deref()
        .is_some_and(|time| format!("{today}T{time}").as_str() <= now);
    if let Some(rule) = &rule {
        let from = shift_day(today, i64::from(passed));
        date = from.and_then(|from| first_day(rule, &from));
    }
    TypedWhen {
        words: title.join(" "),
        date,
        time,
        passed,
        rule,
        parts,
    }
}

fn ends_with(open: &[&str], phrase: &str) -> Option<usize> {
    let phrase: Vec<&str> = phrase.split_whitespace().collect();
    let from = open.len().checked_sub(phrase.len())?;
    open[from..]
        .iter()
        .zip(&phrase)
        .all(|(typed, kept)| typed.eq_ignore_ascii_case(kept))
        .then_some(phrase.len())
        .filter(|count| *count > 0)
}

fn preceded_by(open: &[&str], word: &str) -> usize {
    usize::from(
        open.last()
            .is_some_and(|last| last.eq_ignore_ascii_case(word)),
    )
}

fn trailing_time(open: &[&str]) -> Option<(String, usize)> {
    let spaced = match open {
        [.., clock, half] if half.eq_ignore_ascii_case("am") || half.eq_ignore_ascii_case("pm") => {
            typed_time(&format!("{clock}{half}")).map(|time| (time, 2))
        }
        _ => None,
    };
    let (time, count) = spaced.or_else(|| Some((typed_time(open.last()?)?, 1)))?;
    Some((time, count + preceded_by(&open[..open.len() - count], "at")))
}

fn trailing_day(open: &[&str], today: &str) -> Option<(String, usize)> {
    let last = *open.last()?;
    let day = if last.eq_ignore_ascii_case("today") {
        today.to_owned()
    } else if last.eq_ignore_ascii_case("tomorrow") {
        shift_day(today, 1)?
    } else if is_iso_day(last) && shift_day(last, 0).is_some() {
        last.to_owned()
    } else {
        coming_weekday(open, today)?
    };
    Some((day, 1 + preceded_by(&open[..open.len() - 1], "on")))
}

pub(super) fn is_iso_day(token: &str) -> bool {
    token.len() == 10
        && token.bytes().enumerate().all(|(at, byte)| {
            if at == 4 || at == 7 {
                byte == b'-'
            } else {
                byte.is_ascii_digit()
            }
        })
}

/// The ISO number of a word naming a day. "Sat", "Sun" and "Wed" are English words too, so they name
/// one only with their capital.
fn weekday_of(word: &str) -> Option<u32> {
    Some(match word.to_ascii_lowercase().as_str() {
        "monday" | "mon" => 1,
        "tuesday" | "tue" | "tues" => 2,
        "wednesday" => 3,
        "wed" if word.starts_with('W') => 3,
        "thursday" | "thu" | "thur" | "thurs" => 4,
        "friday" | "fri" => 5,
        "saturday" => 6,
        "sat" if word.starts_with('S') => 6,
        "sunday" => 7,
        "sun" if word.starts_with('S') => 7,
        _ => return None,
    })
}

/// A bare weekday at the end is the next such day, today excluded. It stays unread after a word that
/// says which one ("next Friday", "every 2nd Friday") or offers another ("tomorrow or Friday").
fn coming_weekday(open: &[&str], today: &str) -> Option<String> {
    const QUALIFIERS: &[&str] = &[
        "next", "last", "this", "every", "each", "other", "or", "and", "to", "until", "till",
        "before", "after", "since", "from", "by",
    ];
    let (last, before) = open.split_last()?;
    let wanted = weekday_of(last)?;
    let before = &before[..before.len() - preceded_by(before, "on")];
    let qualified = before.last().is_some_and(|word| {
        QUALIFIERS.iter().any(|q| word.eq_ignore_ascii_case(q)) || ordinal(word).is_some()
    });
    let another = before.iter().any(|word| {
        weekday_of(word).is_some()
            || word.eq_ignore_ascii_case("today")
            || word.eq_ignore_ascii_case("tomorrow")
    });
    if qualified || another {
        return None;
    }
    let now = civil::iso_weekday_of(today)?;
    let ahead = (wanted + 6 - now) % 7 + 1;
    shift_day(today, i64::from(ahead))
}

/// "daily", or "every" and what it repeats on, as the rule it stands for. "Every" stays a plain word
/// when the rest is anything else ("every guest").
fn trailing_repeat(open: &[&str]) -> Option<(String, usize)> {
    let (last, before) = open.split_last()?;
    if last.eq_ignore_ascii_case("daily") {
        let named = before.last().is_some_and(|word| {
            ["the", "a", "my", "our"]
                .iter()
                .any(|article| word.eq_ignore_ascii_case(article))
        });
        return (!named).then(|| ("FREQ=DAILY".to_owned(), 1));
    }
    let at = open
        .iter()
        .rposition(|word| word.eq_ignore_ascii_case("every"))?;
    let rule = every(&open[at + 1..])?;
    Some((rrule::parse(&rule)?.to_canonical(), open.len() - at))
}

fn every(what: &[&str]) -> Option<String> {
    const NUMBERS: [&str; 5] = ["two", "three", "four", "five", "six"];
    let what: Vec<String> = what
        .iter()
        .flat_map(|word| word.split(','))
        .filter(|word| !word.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    let what: Vec<&str> = what.iter().map(String::as_str).collect();
    let (first, rest) = what.split_first()?;
    let number = first
        .parse::<u64>()
        .ok()
        .filter(|n| (2..=999).contains(n))
        .or_else(|| {
            let at = NUMBERS.iter().position(|number| number == first)?;
            u64::try_from(at + 2).ok()
        });
    let (interval, unit, rest) = match (number, *first) {
        (Some(n), _) => (n, rest.first()?.strip_suffix('s')?, &rest[1..]),
        (None, "other") => (2, *rest.first()?, rest),
        (None, unit) => (1, unit, &what[..]),
    };
    let single = |freq: &str| Some(format!("FREQ={freq};INTERVAL={interval}"));
    if number.is_some() && !rest.is_empty() {
        return None;
    }
    if number.is_some() || rest.len() == 1 {
        match unit {
            "day" => return single("DAILY"),
            "week" => return single("WEEKLY"),
            "month" => return single("MONTHLY"),
            "year" => return single("YEARLY"),
            "weekday" if interval == 1 => {
                return Some("FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR".to_owned());
            }
            _ if number.is_some() => return None,
            _ => {}
        }
    }
    let day_of_month = match rest {
        [day] | [day, "of", "the", "month"] if interval == 1 => ordinal(day),
        _ => None,
    };
    if let Some(day) = day_of_month {
        return Some(format!("FREQ=MONTHLY;BYMONTHDAY={day}"));
    }
    named_days(rest).map(|days| format!("FREQ=WEEKLY;INTERVAL={interval};BYDAY={days}"))
}

/// "Mon, Wed and Fri" as `BYDAY` tokens. The list ends on a day and names none twice.
fn named_days(what: &[&str]) -> Option<String> {
    const TOKENS: [&str; 7] = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"];
    let mut days = std::collections::BTreeSet::new();
    let mut joined = true;
    for word in what {
        if ["and", "&"].contains(word) {
            if std::mem::replace(&mut joined, true) {
                return None;
            }
            continue;
        }
        let mut capital = word.to_string();
        capital.get_mut(..1)?.make_ascii_uppercase();
        if !days.insert(weekday_of(&capital)?) {
            return None;
        }
        joined = false;
    }
    (!joined).then(|| {
        days.iter()
            .map(|day| TOKENS[(*day as usize) - 1])
            .collect::<Vec<_>>()
            .join(",")
    })
}

/// "1st" to "31st".
fn ordinal(word: &str) -> Option<u32> {
    let digits = word.trim_end_matches(|ch: char| ch.is_ascii_alphabetic());
    let day = digits
        .parse::<u32>()
        .ok()
        .filter(|day| (1..=31).contains(day))?;
    let ending = match (day % 10, day) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    word[digits.len()..]
        .eq_ignore_ascii_case(ending)
        .then_some(day)
}

/// "10am", "6:30pm" or "18:00" as `HH:MM`. A bare number is not a time.
fn typed_time(token: &str) -> Option<String> {
    let lower = token.to_ascii_lowercase();
    let (digits, half) = if let Some(rest) = lower.strip_suffix("am") {
        (rest, Some(0))
    } else if let Some(rest) = lower.strip_suffix("pm") {
        (rest, Some(12))
    } else {
        (lower.as_str(), None)
    };
    let (hour, minute) = match digits.split_once(':') {
        Some((hour, minute)) if minute.len() == 2 => (hour, minute.parse::<u32>().ok()?),
        Some(_) => return None,
        None if half.is_some() => (digits, 0),
        None => return None,
    };
    let mut hour = hour.parse::<u32>().ok()?;
    if let Some(add) = half {
        if !(1..=12).contains(&hour) {
            return None;
        }
        hour = hour % 12 + add;
    }
    (hour < 24 && minute < 60).then(|| format!("{hour:02}:{minute:02}"))
}

/// `phrase` as it stands in the line, whose tags the reader never saw.
fn as_typed(line: &str, phrase: &str) -> Option<String> {
    let place = |token: &str| token.as_ptr().addr() - line.as_ptr().addr();
    let mut wanted = phrase.split_whitespace().rev().peekable();
    let mut end = None;
    let mut start = 0;
    for token in line.split_whitespace().rev() {
        if split_tags(token).0.is_empty() {
            continue;
        }
        let Some(word) = wanted.peek() else { break };
        if token == *word {
            wanted.next();
            start = place(token);
            end.get_or_insert(start + token.len());
        } else if end.is_some() {
            return None;
        }
    }
    wanted.peek().is_none().then_some(())?;
    line.get(start..end?).map(str::to_owned)
}

/// Tints the words read from `line`, with a chip for each reading that is `in_force`. A chip's cross
/// keeps its words in the title.
pub(super) fn mark(
    b: &mut Build<'_>,
    mut field: form::Field,
    line: &str,
    read: &TypedWhen,
    in_force: impl Fn(Kind) -> bool,
) -> form::Field {
    for part in &read.parts {
        if let Some(typed) = as_typed(line, &part.phrase) {
            field = field.read_word(&typed);
        }
        if !in_force(part.kind) {
            continue;
        }
        let day = read.date.as_deref().unwrap_or_default();
        let (name, icon, label) = match part.kind {
            Kind::Day => ("day", "Calendar", civil::short(EN, day, &b.door.today())),
            Kind::Time => (
                "time",
                "Clock",
                b.door.time_at(read.time.as_deref().unwrap_or_default()),
            ),
            Kind::Repeat => (
                "repeat",
                "Repeat",
                super::schedule_words::repeat_from(
                    EN,
                    read.rule.as_deref().unwrap_or_default(),
                    RecurrenceAnchor::Scheduled,
                ),
            ),
        };
        let mut chip = blocks::removable_chip(
            &mut b.sel,
            &format!("typed/{name}/keep"),
            &label,
            Handler::Tag(format!("{KEEP}{}", part.phrase)),
        );
        icon.clone_into(&mut chip.icon);
        chip.remove_label = fill(&words::typed_keep(EN), &[("words", &part.phrase)]);
        field = field.chip(chip);
    }
    field
}

/// The phrase a chip's cross keeps as words.
pub(super) fn kept_phrase(tag: &str) -> Option<&str> {
    tag.strip_prefix(KEEP)
}

/// What else the reader knows, under the line that was read as a repeat.
pub(super) fn hint() -> wire::RoomBlock {
    blocks::footnote(&words::typed_also(EN))
}

#[cfg(test)]
mod tests {
    use super::{Kind, TypedWhen, as_typed, phrases_in, read_day, read_when};

    /// Friday 27 November 2026, before anything the tests type.
    const NOW: &str = "2026-11-27T05:00";

    fn read(line: &str) -> TypedWhen {
        read_when(line, NOW, &[])
    }

    fn read_as(line: &str) -> Option<(String, String)> {
        let read = read(line);
        let due = read.due(None, "2026-11-27")?;
        Some((read.words, due))
    }

    fn found(words: &str, due: &str) -> Option<(String, String)> {
        Some((words.to_owned(), due.to_owned()))
    }

    #[test]
    fn quick_add_reads_a_trailing_time_and_never_a_bare_number() {
        assert_eq!(
            read_as("Get passport photos tomorrow 10am"),
            found("Get passport photos", "2026-11-28T10:00")
        );
        assert_eq!(
            read_as("Call the bank at 18:30"),
            found("Call the bank", "2026-11-27T18:30")
        );
        assert_eq!(read_as("Buy eggs 12"), None);
        assert_eq!(read_as("Meet at 1 pm"), found("Meet", "2026-11-27T13:00"));
        assert_eq!(read_as("Meet 1:30 pm"), found("Meet", "2026-11-27T13:30"));
        assert_eq!(read_as("Page 3 1pm"), found("Page 3", "2026-11-27T13:00"));
        assert_eq!(read_as("Meet at 13pm"), None);
        assert_eq!(
            read_as("Dentist at 3pm tomorrow"),
            found("Dentist", "2026-11-28T15:00"),
            "the time may come before the day"
        );
    }

    #[test]
    fn quick_add_parses_only_a_clear_trailing_date_and_validates_it() {
        assert_eq!(
            read_as("Pick up library books tomorrow"),
            found("Pick up library books", "2026-11-28")
        );
        assert_eq!(
            read_as("Renew permit on 2026-12-02"),
            found("Renew permit", "2026-12-02")
        );
        for unread in [
            "Pick up books tomorrow or Friday",
            "Pick up books 2026-99-99",
        ] {
            assert_eq!(read_as(unread), None, "{unread}");
            assert_eq!(read(unread).words, unread);
        }
    }

    #[test]
    fn a_trailing_bare_weekday_is_the_next_such_day() {
        assert_eq!(
            read_as("Lunch with Maya Friday 1pm"),
            found("Lunch with Maya", "2026-12-04T13:00"),
            "today is a Friday, so Friday is a week on"
        );
        assert_eq!(
            read_as("Call the bank on Mon"),
            found("Call the bank", "2026-11-30")
        );
        assert_eq!(
            read_as("Water plants Sat"),
            found("Water plants", "2026-11-28")
        );
        for unread in [
            "Lunch next Friday",
            "Gym each Monday",
            "Gym every 2nd Friday",
            "Finish before Fri",
            "Pick up books today or on Friday",
            "Sit in the sun",
            "Buy a fridge",
        ] {
            assert_eq!(read_as(unread), None, "{unread}");
        }
    }

    #[test]
    fn a_trailing_repeat_is_its_rule_and_the_first_day_it_lands_on() {
        for (typed, rule, first) in [
            ("every day", "FREQ=DAILY", "2026-11-27"),
            ("daily", "FREQ=DAILY", "2026-11-27"),
            ("every other day", "FREQ=DAILY;INTERVAL=2", "2026-11-27"),
            (
                "every weekday",
                "FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR",
                "2026-11-27",
            ),
            ("every Monday", "FREQ=WEEKLY;BYDAY=MO", "2026-11-30"),
            ("Every friday", "FREQ=WEEKLY;BYDAY=FR", "2026-11-27"),
            ("every Mon and Thu", "FREQ=WEEKLY;BYDAY=MO,TH", "2026-11-30"),
            (
                "every fri, wed and mon",
                "FREQ=WEEKLY;BYDAY=MO,WE,FR",
                "2026-11-27",
            ),
            (
                "every other Friday",
                "FREQ=WEEKLY;INTERVAL=2;BYDAY=FR",
                "2026-11-27",
            ),
            ("every 2 weeks", "FREQ=WEEKLY;INTERVAL=2", "2026-11-27"),
            ("every 1st", "FREQ=MONTHLY;BYMONTHDAY=1", "2026-12-01"),
            (
                "every 22nd of the month",
                "FREQ=MONTHLY;BYMONTHDAY=22",
                "2026-12-22",
            ),
            ("every 3 months", "FREQ=MONTHLY;INTERVAL=3", "2026-11-27"),
            (
                "every three months",
                "FREQ=MONTHLY;INTERVAL=3",
                "2026-11-27",
            ),
            ("every year", "FREQ=YEARLY", "2026-11-27"),
        ] {
            for (time, due) in [
                ("", first.to_owned()),
                (" 7am", format!("{first}T07:00")),
                (" at 07:00", format!("{first}T07:00")),
            ] {
                let line = format!("Gym {typed}{time}");
                let read = read(&line);
                assert_eq!(read.words, "Gym", "{line}");
                assert_eq!(read.rule.as_deref(), Some(rule), "{line}");
                assert_eq!(read.due(None, "2026-11-27"), Some(due), "{line}");
                assert_eq!(read.phrase(Kind::Repeat), Some(typed), "{line}");
            }
        }
    }

    #[test]
    fn every_stays_a_word_unless_it_clearly_repeats() {
        for unread in [
            "Email every guest",
            "Check every room twice",
            "Read the daily",
            "Count every 1",
            "Gym every 2 Fridays",
            "Gym every Mon and",
            "Gym every Mon and Mon",
            "Gym every 1th",
            "Gym every days",
            "Every Monday",
        ] {
            let read = read(unread);
            assert!(read.parts.is_empty(), "{unread}");
            assert_eq!(read.words, unread);
        }
        assert_eq!(
            read_as("Email every guest Monday"),
            found("Email every guest", "2026-11-30")
        );
    }

    #[test]
    fn a_repeat_starts_at_its_next_time_when_todays_has_passed() {
        let first = |line| read_when(line, "2026-11-27T10:00", &[]).due(None, "2026-11-27");
        assert_eq!(
            first("Stretch every day 7am").as_deref(),
            Some("2026-11-28T07:00")
        );
        assert_eq!(
            first("Gym every Friday 7am").as_deref(),
            Some("2026-12-04T07:00")
        );
        assert_eq!(
            first("Gym every Friday 11am").as_deref(),
            Some("2026-11-27T11:00")
        );
    }

    #[test]
    fn a_time_alone_is_the_next_time_it_comes_and_a_day_typed_stands() {
        let due = |line: &str, now: &str| {
            read_when(line, now, &[])
                .due(None, &now[..10])
                .unwrap_or_default()
        };
        for (typed, now, next) in [
            ("7am", "2026-11-27T06:59", "2026-11-27T07:00"),
            ("7am", "2026-11-27T07:00", "2026-11-28T07:00"),
            ("7am", "2026-11-27T07:01", "2026-11-28T07:00"),
            ("23:59", "2026-11-27T23:58", "2026-11-27T23:59"),
            ("23:59", "2026-11-27T23:59", "2026-11-28T23:59"),
            ("12am", "2026-11-30T23:59", "2026-12-01T00:00"),
            ("12am", "2026-12-01T00:00", "2026-12-02T00:00"),
            ("today 9am", "2026-11-27T12:00", "2026-11-27T09:00"),
            ("tomorrow 9am", "2026-11-27T12:00", "2026-11-28T09:00"),
        ] {
            assert_eq!(due(&format!("Gym {typed}"), now), next, "{typed} at {now}");
        }
        assert_eq!(
            read_when("Gym 7am", "2026-11-27T19:46", &[])
                .due(Some("2026-11-27"), "2026-11-27")
                .as_deref(),
            Some("2026-11-27T07:00"),
            "a day picked stands too"
        );
    }

    #[test]
    fn a_kept_phrase_stays_in_the_title_and_the_rest_is_still_read() {
        let kept = |phrases: &[&str]| {
            let phrases: Vec<String> = phrases.iter().map(|p| (*p).to_owned()).collect();
            let read = read_when("Gym every Monday 7am", NOW, &phrases);
            (read.words, read.date, read.time, read.rule)
        };
        let monday = || Some("FREQ=WEEKLY;BYDAY=MO".to_owned());
        assert_eq!(
            kept(&["7am"]),
            (
                "Gym 7am".to_owned(),
                Some("2026-11-30".to_owned()),
                None,
                monday()
            )
        );
        assert_eq!(
            kept(&["every monday"]),
            (
                "Gym every Monday".to_owned(),
                None,
                Some("07:00".to_owned()),
                None
            )
        );
        assert_eq!(
            kept(&["7am", "every Monday"]),
            ("Gym every Monday 7am".to_owned(), None, None, None)
        );
        assert_eq!(
            phrases_in("Gym every Monday 7am", NOW),
            ["every Monday", "7am"]
        );
        assert!(phrases_in("Pick up library books", NOW).is_empty());
    }

    #[test]
    fn a_line_for_an_event_reads_no_repeat() {
        let read = read_day("Standup every Monday 9am", NOW);
        assert_eq!(read.words, "Standup every Monday");
        assert_eq!(read.time.as_deref(), Some("09:00"));
        assert!(read.date.is_none() && read.rule.is_none());
    }

    #[test]
    fn the_words_read_are_found_as_they_stand_in_the_line() {
        let line = "Gym  every   Monday 7am #health";
        assert_eq!(
            as_typed(line, "every Monday").as_deref(),
            Some("every   Monday")
        );
        assert_eq!(as_typed(line, "7am").as_deref(), Some("7am"));
        assert_eq!(as_typed(line, "every Tuesday"), None);
    }
}
