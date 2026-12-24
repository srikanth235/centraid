use std::borrow::Cow;

use crate::turn_guards::{normalize_spaced_words, normalized_words};

fn says(spaced: &str, phrases: &[&str]) -> bool {
    phrases.iter().any(|p| spaced.contains(&format!(" {p} ")))
}

const WEEKDAYS: [&str; 7] = [
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
];

fn follows_a_bare_hour(word: &str) -> bool {
    WEEKDAYS.contains(&word)
        || matches!(
            word,
            "on" | "for"
                | "with"
                | "in"
                | "and"
                | "to"
                | "tomorrow"
                | "today"
                | "tonight"
                | "this"
                | "next"
                | "every"
                | "daily"
                | "weekly"
                | "each"
                | "please"
                | "sharp"
                | "then"
                | "from"
                | "until"
                | "till"
                | "but"
                | "instead"
                | "morning"
                | "afternoon"
                | "evening"
                | "night"
        )
}

fn small_number(word: &str) -> Option<i8> {
    const WORDS: [&str; 12] = [
        "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven",
        "twelve",
    ];
    WORDS
        .iter()
        .position(|w| *w == word)
        .and_then(|i| i8::try_from(i + 1).ok())
}

fn hour_said(word: &str) -> Option<i8> {
    small_number(word).or_else(|| word.parse().ok().filter(|h| (1..=12).contains(h)))
}

fn minutes_said(words: &[&str]) -> Option<(i8, usize)> {
    match words {
        ["twenty", "five", ..] => Some((25, 2)),
        ["quarter", ..] => Some((15, 1)),
        ["half", ..] => Some((30, 1)),
        ["five" | "5", ..] => Some((5, 1)),
        ["ten" | "10", ..] => Some((10, 1)),
        ["twenty" | "20", ..] => Some((20, 1)),
        ["twenty-five" | "25", ..] => Some((25, 1)),
        _ => None,
    }
}

fn minutes_after_the_hour(words: &[&str]) -> Option<(i8, usize)> {
    match words {
        ["forty", "five", ..] => Some((45, 2)),
        ["forty-five", ..] => Some((45, 1)),
        ["thirty", ..] => Some((30, 1)),
        ["fifteen", ..] => Some((15, 1)),
        _ => None,
    }
}

fn length_said(words: &[&str]) -> Option<(String, usize)> {
    let (minutes, used) = match words {
        ["half", "an" | "a", "hour", ..] => (30, 3),
        ["half-an-hour", ..] => (30, 1),
        ["an" | "one", "hour", "and", "a", "half", ..] => (90, 5),
        ["one" | "1", "and", "a", "half", "hours", ..] => (90, 5),
        _ => return None,
    };
    Some((format!("{minutes} minutes"), used))
}

fn clock_said(before: Option<&str>, words: &[&str], in_range: bool) -> Option<(String, usize)> {
    if matches!(words, ["noon" | "midday", ..]) {
        return Some(("12pm".to_owned(), 1));
    }
    let timed = matches!(
        before,
        Some("at" | "by" | "around" | "about" | "before" | "after" | "until" | "till")
    );
    let article = usize::from(matches!(words, ["a", "quarter", ..]));
    if let Some((minutes, used)) = minutes_said(&words[article..]) {
        let at = article + used;
        let hour = |i: usize| words.get(i).copied().and_then(hour_said);
        match words.get(at).copied() {
            Some("past") => {
                if let Some(hour) = hour(at + 1) {
                    return Some((format!("{hour}:{minutes:02}"), at + 2));
                }
            }
            Some("to") if minutes != 30 && !in_range && (timed || minutes == 15) => {
                if let Some(hour) = hour(at + 1) {
                    let hour = if hour == 1 { 12 } else { hour - 1 };
                    return Some((format!("{hour}:{:02}", 60 - minutes), at + 2));
                }
            }
            Some(_) if minutes == 30 && timed => {
                if let Some(hour) = hour(at) {
                    return Some((format!("{hour}:30"), at + 1));
                }
            }
            _ => {}
        }
    }
    let hour = small_number(words.first()?)?;
    let (digits, used) = minutes_after_the_hour(&words[1..])
        .map_or((hour.to_string(), 1), |(minutes, used)| {
            (format!("{hour}:{minutes:02}"), used + 1)
        });
    let next = words.get(used).copied();
    let marked = matches!(
        next,
        Some("am" | "pm" | "a.m" | "p.m" | "o'clock" | "oclock")
    );
    let digits = if before == Some("after") && used == 1 && !marked {
        format!("{digits}:00")
    } else {
        digits
    };
    (marked || (timed && next.is_none_or(follows_a_bare_hour))).then_some((digits, used))
}

pub(crate) fn time_in_digits(user_text: &str) -> Cow<'_, str> {
    let spaced = normalize_spaced_words(user_text);
    if user_text.contains(['"', '\u{201c}'])
        || says(
            &spaced,
            &[
                "note", "notes", "jot", "journal", "called", "titled", "says", "look at",
            ],
        )
    {
        return Cow::Borrowed(user_text);
    }
    let lowered = user_text.to_lowercase().replace('\u{2019}', "'");
    let raw: Vec<&str> = user_text.split(' ').collect();
    let cores: Vec<&str> = lowered
        .split(' ')
        .map(|w| w.trim_end_matches(['.', ',', ';', '!', '?']))
        .collect();
    let in_range = says(&spaced, &["from", "between"]);
    let mut out: Vec<String> = Vec::with_capacity(raw.len());
    let mut i = 0;
    let mut changed = false;
    while i < raw.len() {
        let before = i.checked_sub(1).map(|p| cores[p]);
        if let Some((digits, used)) =
            length_said(&cores[i..]).or_else(|| clock_said(before, &cores[i..], in_range))
        {
            let last = raw[i + used - 1];
            let stop = last.trim_end_matches(['.', ',', ';', '!', '?']).len();
            out.push(format!("{digits}{}", &last[stop..]));
            i += used;
            changed = true;
        } else {
            out.push(raw[i].to_owned());
            i += 1;
        }
    }
    if changed {
        Cow::Owned(out.join(" "))
    } else {
        Cow::Borrowed(user_text)
    }
}

pub(crate) fn ordinal_reference(surface: &str) -> Option<Ordinal> {
    let words = normalized_words(surface);
    let core: Vec<&str> = words
        .iter()
        .map(String::as_str)
        .filter(|w| !matches!(*w, "the" | "that" | "one" | "item"))
        .collect();
    match core.as_slice() {
        [only] => ordinal_word(only),
        _ => None,
    }
}

fn ordinal_word(word: &str) -> Option<Ordinal> {
    let nth = match word {
        "first" => 1,
        "second" => 2,
        "third" => 3,
        "fourth" => 4,
        "fifth" => 5,
        "sixth" => 6,
        "seventh" => 7,
        "eighth" => 8,
        "ninth" => 9,
        "tenth" => 10,
        "last" => return Some(Ordinal::Last),
        other => ["st", "nd", "rd", "th"]
            .iter()
            .find_map(|s| other.strip_suffix(s))?
            .parse::<usize>()
            .ok()
            .filter(|n| *n > 0)?,
    };
    Some(Ordinal::Nth(nth))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ordinal {
    Nth(usize),
    Last,
}

pub(crate) fn pointed_ordinal(user_text: &str) -> Option<Ordinal> {
    let words = normalized_words(user_text);
    words.windows(3).find_map(|w| {
        if !matches!(w[0].as_str(), "the" | "that") || w[2] != "one" {
            return None;
        }
        ordinal_word(&w[1])
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_said_in_words_is_read_in_digits() {
        for (said, read) in [
            (
                "feed the cat tomorrow at half past six",
                "feed the cat tomorrow at 6:30",
            ),
            ("call Priya at quarter to nine.", "call Priya at 8:45."),
            (
                "lunch at a quarter past one, please",
                "lunch at 1:15, please",
            ),
            ("leave at ten to six tomorrow", "leave at 5:50 tomorrow"),
            ("train at twenty five past 7", "train at 7:25"),
            ("be there by quarter to one", "be there by 12:45"),
            ("gym at seven thirty tonight", "gym at 7:30 tonight"),
            ("lock up at eleven tonight", "lock up at 11 tonight"),
            ("supper at half eight", "supper at 8:30"),
            (
                "ring Sam at five o\u{2019}clock",
                "ring Sam at 5 o\u{2019}clock",
            ),
            ("stretch at noon tomorrow", "stretch at 12pm tomorrow"),
            (
                "events after seven in the evening",
                "events after 7:00 in the evening",
            ),
            ("I ran for half an hour", "I ran for 30 minutes"),
            (
                "swam for an hour and a half today",
                "swam for 90 minutes today",
            ),
        ] {
            assert_eq!(time_in_digits(said), read, "{said}");
        }
        for kept in [
            "ten to six people are coming",
            "open from ten to six",
            "invite two friends to dinner at three oaks",
            "spent a quarter to half of it",
            "leave half an apple",
            "add a note: the bus leaves at half past six",
            "event \"Half past six club\" on friday",
            "remind me at 7pm",
        ] {
            assert_eq!(time_in_digits(kept), kept);
        }
    }

    #[test]
    fn ordinals_resolve_visible_positions() {
        assert_eq!(
            pointed_ordinal("where is the second one"),
            Some(Ordinal::Nth(2))
        );
        assert_eq!(pointed_ordinal("open the last one"), Some(Ordinal::Last));
        assert_eq!(pointed_ordinal("the 3rd one"), Some(Ordinal::Nth(3)));
        assert_eq!(pointed_ordinal("my second meeting"), None);
        assert_eq!(pointed_ordinal("i only need one"), None);
        assert_eq!(ordinal_reference("the second one"), Some(Ordinal::Nth(2)));
        assert_eq!(ordinal_reference("last"), Some(Ordinal::Last));
        assert_eq!(ordinal_reference("second draft"), None);
    }
}
