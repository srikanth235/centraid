use std::collections::{BTreeMap, BTreeSet};

use crate::temporal::parse_month_name;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LexedTurn {
    pub numbers: Vec<String>,
    unit_numbers: BTreeMap<&'static str, BTreeSet<String>>,
    pub money: Vec<String>,
    pub phones: Vec<String>,
    pub emails: Vec<String>,
    pub months: Vec<i8>,
    pub month_days: Vec<u8>,
    pub month_years: Vec<u16>,
    pub other_time_words: bool,
    pub has_since: bool,
}

impl LexedTurn {
    #[must_use]
    pub fn extract(user_text: &str, ocr_lines: &[String], prev_stmt: Option<&str>) -> Self {
        let mut nums = BTreeSet::new();
        let mut unit_numbers = BTreeMap::new();
        let mut money = BTreeSet::new();
        let mut phones = BTreeSet::new();
        let mut emails = BTreeSet::new();

        for text in std::iter::once(user_text)
            .chain(ocr_lines.iter().map(String::as_str))
            .chain(prev_stmt.into_iter())
        {
            extract_from_text(
                text,
                &mut nums,
                &mut money,
                &mut phones,
                &mut emails,
                &mut unit_numbers,
            );
        }

        let mut typed = BTreeSet::new();
        extract_from_text(
            user_text,
            &mut typed,
            &mut BTreeSet::new(),
            &mut BTreeSet::new(),
            &mut BTreeSet::new(),
            &mut BTreeMap::new(),
        );
        let month_days: BTreeSet<u8> = typed
            .iter()
            .filter_map(|n| n.parse::<u8>().ok())
            .filter(|n| (1..=31).contains(n))
            .collect();
        let month_years: BTreeSet<u16> = typed.iter().filter_map(|n| year_number(n)).collect();
        let words = date_words(user_text);
        let priority = words.iter().any(|word| word == "priority");
        for word in &words {
            if !priority && matches!(word.as_str(), "highest" | "top" | "normal" | "none") {
                continue;
            }
            if let Some(level) = centraid_domain::apps::reminders::Priority::named(word) {
                unit_numbers
                    .entry("priority")
                    .or_default()
                    .insert(level.value().to_string());
            }
        }
        if (priority
            && words
                .iter()
                .any(|w| matches!(w.as_str(), "no" | "without" | "clear" | "remove" | "zero")))
            || words
                .iter()
                .any(|w| matches!(w.as_str(), "unprioritized" | "unprioritised"))
        {
            unit_numbers
                .entry("priority")
                .or_default()
                .insert(centraid_domain::apps::reminders::Priority::None.value().to_string());
        }

        Self {
            numbers: nums.into_iter().collect(),
            unit_numbers,
            money: money.into_iter().collect(),
            phones: phones.into_iter().collect(),
            emails: emails.into_iter().collect(),
            months: typed_months(user_text),
            month_days: month_days.into_iter().collect(),
            month_years: month_years.into_iter().collect(),
            other_time_words: words.iter().any(|w| is_other_time_word(w)),
            has_since: words.iter().any(|w| w == "since")
                || (words.iter().any(|w| w == "from")
                    && words
                        .iter()
                        .any(|w| matches!(w.as_str(), "now" | "today" | "onwards"))
                    && words
                        .iter()
                        .any(|w| matches!(w.as_str(), "till" | "until" | "to" | "onwards"))),
        }
    }

    pub(crate) fn converted_numbers(&self, field: &str) -> impl Iterator<Item = &str> {
        self.unit_numbers
            .get(field)
            .into_iter()
            .flatten()
            .map(String::as_str)
    }

    pub(crate) fn allows_number(&self, field: &str, num: &str) -> bool {
        self.contains_number(num) || self.converted_numbers(field).any(|n| n == num)
    }

    #[must_use]
    pub fn contains_number(&self, num: &str) -> bool {
        let clean = num.trim().replace(',', "");
        self.numbers.iter().any(|n| n == &clean)
    }
}

fn date_words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_ascii_lowercase)
        .collect()
}

fn year_number(word: &str) -> Option<u16> {
    (word.len() == 4)
        .then(|| word.parse::<u16>().ok())
        .flatten()
        .filter(|y| (1900..=2099).contains(y))
}

fn is_day_or_year(word: &str) -> bool {
    let digits = ["st", "nd", "rd", "th"]
        .iter()
        .find_map(|suffix| word.strip_suffix(suffix))
        .unwrap_or(word);
    digits.parse::<u8>().is_ok_and(|n| (1..=31).contains(&n)) || year_number(word).is_some()
}

fn typed_months(text: &str) -> Vec<i8> {
    let capitalised: Vec<bool> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| w.starts_with(char::is_uppercase))
        .collect();
    let words = date_words(text);
    let mut months = Vec::new();
    for (idx, word) in words.iter().enumerate() {
        let Some(month) = parse_month_name(word) else {
            continue;
        };
        let prev = idx.checked_sub(1).map(|i| words[i].as_str());
        let next = words.get(idx + 1).map(String::as_str);
        let reads_as_month = !matches!(word.as_str(), "may" | "march" | "mar")
            || prev.is_some_and(|p| {
                matches!(
                    p,
                    "in" | "for"
                        | "during"
                        | "since"
                        | "until"
                        | "till"
                        | "by"
                        | "of"
                        | "from"
                        | "to"
                        | "last"
                        | "this"
                        | "next"
                        | "and"
                        | "vs"
                        | "versus"
                        | "or"
                        | "between"
                        | "through"
                )
            })
            || (prev == Some("than") && !(word == "may" && next == Some("be")))
            || prev.is_some_and(is_day_or_year)
            || next.is_some_and(is_day_or_year)
            || (capitalised[idx]
                && !(idx == 0
                    && next.is_some_and(|n| {
                        matches!(
                            n,
                            "i" | "we"
                                | "you"
                                | "he"
                                | "she"
                                | "they"
                                | "it"
                                | "this"
                                | "that"
                                | "my"
                                | "the"
                                | "be"
                        )
                    })));
        if reads_as_month && !months.contains(&month) {
            months.push(month);
        }
    }
    months
}

fn is_other_time_word(word: &str) -> bool {
    matches!(
        word,
        "today"
            | "tonight"
            | "tomorrow"
            | "yesterday"
            | "monday"
            | "mondays"
            | "tuesday"
            | "tuesdays"
            | "wednesday"
            | "wednesdays"
            | "thursday"
            | "thursdays"
            | "friday"
            | "fridays"
            | "saturday"
            | "saturdays"
            | "sunday"
            | "sundays"
            | "week"
            | "weeks"
            | "weekend"
            | "weekends"
            | "month"
            | "months"
            | "year"
            | "years"
            | "day"
            | "days"
            | "ago"
            | "christmas"
            | "xmas"
            | "valentine"
            | "valentines"
    )
}

#[must_use]
pub fn prior_money(reply: &str) -> Vec<String> {
    LexedTurn::extract("", &[], Some(reply)).money
}

fn is_iso_date_span(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b[..4].iter().all(u8::is_ascii_digit)
        && b[5..7].iter().all(u8::is_ascii_digit)
        && b[8..10].iter().all(u8::is_ascii_digit)
}

fn find_phone_spans(text: &str) -> Vec<(usize, usize)> {
    let bytes = text.as_bytes();
    let mut spans = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let starts_phone = bytes[i].is_ascii_digit()
            || (bytes[i] == b'+' && i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit());
        if !starts_phone {
            i += 1;
            continue;
        }
        let start = i;
        let has_plus = bytes[i] == b'+';
        if has_plus {
            i += 1;
        }
        let mut digits = 0usize;
        let mut groups = 0usize;
        let mut cur_digits = 0usize;
        let mut last_digit_end = start;
        let mut j = i;
        while j < bytes.len() {
            let ch = bytes[j];
            if ch.is_ascii_digit() {
                cur_digits += 1;
                digits += 1;
                j += 1;
                last_digit_end = j;
            } else if matches!(ch, b' ' | b'-' | b'.' | b'(' | b')')
                && j + 1 < bytes.len()
                && (bytes[j + 1].is_ascii_digit() || matches!(bytes[j + 1], b'(' | b')'))
            {
                if cur_digits > 0 {
                    groups += 1;
                    cur_digits = 0;
                }
                if ch == b' ' && j + 2 < bytes.len() && bytes[j + 1] == b' ' {
                    break;
                }
                j += 1;
            } else {
                break;
            }
        }
        if cur_digits > 0 {
            groups += 1;
        }
        let raw = &text[start..last_digit_end];
        let after_ok =
            last_digit_end == bytes.len() || !bytes[last_digit_end].is_ascii_alphanumeric();
        let before_ok = start == 0 || !bytes[start - 1].is_ascii_alphanumeric();
        let valid_phone = before_ok
            && after_ok
            && !is_iso_date_span(raw)
            && !raw.contains('.')
            && ((9..=15).contains(&digits)
                || ((has_plus || groups >= 2) && (7..=15).contains(&digits)))
            && (groups == 1 || raw.bytes().any(|c| c == b'-' || c == b' ' || c == b'+'))
            && !(raw.starts_with("20") && groups >= 2 && raw.contains('-'));
        if valid_phone {
            spans.push((start, last_digit_end));
            i = last_digit_end;
        } else {
            i = last_digit_end.max(start + 1);
        }
    }
    spans
}

fn normalized_measure(number: &str, suffix: &str) -> Option<(&'static str, String)> {
    let unit = suffix
        .trim_start()
        .split(|c: char| !c.is_alphanumeric())
        .next()?;
    let (field, multiplier) = match unit.to_ascii_lowercase().as_str() {
        "km" | "kilometre" | "kilometres" | "kilometer" | "kilometers" => ("distance_m", 1000_u64),
        "min" | "mins" | "minute" | "minutes" => ("moving_s", 60_u64),
        _ => return None,
    };
    let digits = number.split_once('.').map_or(0, |(_, f)| f.len());
    let divisor = 10_u64.checked_pow(u32::try_from(digits).ok()?)?;
    let scaled = number
        .replace('.', "")
        .parse::<u64>()
        .ok()?
        .checked_mul(multiplier)?;
    scaled
        .is_multiple_of(divisor)
        .then(|| (field, (scaled / divisor).to_string()))
}

fn extract_from_text(
    text: &str,
    nums: &mut BTreeSet<String>,
    money: &mut BTreeSet<String>,
    phones: &mut BTreeSet<String>,
    emails: &mut BTreeSet<String>,
    unit_numbers: &mut BTreeMap<&'static str, BTreeSet<String>>,
) {
    let phone_spans = find_phone_spans(text);
    let in_phone_span = |pos: usize| phone_spans.iter().any(|&(s, e)| pos >= s && pos < e);
    for &(s, e) in &phone_spans {
        let trimmed = text[s..e].trim();
        if !trimmed.is_empty() {
            phones.insert(trimmed.to_owned());
        }
    }

    let mut prev_num: Option<String> = None;
    let mut byte_idx = 0usize;
    for chunk in text.split_inclusive(char::is_whitespace) {
        let raw_tok = chunk.trim_end_matches(char::is_whitespace);
        let tok_start = byte_idx;
        byte_idx += chunk.len();
        let tok = raw_tok.trim_matches(|c: char| {
            matches!(
                c,
                ',' | '.' | ';' | ':' | '!' | '?' | '(' | ')' | '[' | ']' | '\'' | '"'
            )
        });
        if tok.is_empty() {
            prev_num = None;
            continue;
        }
        let tok_offset = tok_start + raw_tok.find(tok).unwrap_or(0);
        if in_phone_span(tok_offset) {
            prev_num = None;
            continue;
        }
        if let Some((sym, code)) = leading_currency(tok) {
            let num_part = tok[sym.len()..].replace(',', "");
            if is_plain_number(&num_part) {
                nums.insert(num_part.clone());
                money.insert(format!("{sym}{num_part}"));
                money.insert(format!("{num_part} {code}"));
                prev_num = Some(num_part);
                continue;
            }
            prev_num = None;
            continue;
        }
        if let Some(ref num) = prev_num
            && let Some((sym, code)) = currency_word(tok)
        {
            money.insert(format!("{sym}{num}"));
            money.insert(format!("{num} {code}"));
            prev_num = None;
            continue;
        }
        let plain_candidate = tok.replace(',', "");
        if is_plain_number(&plain_candidate) {
            prev_num = Some(plain_candidate);
        } else {
            prev_num = None;
        }
        if let Some(at_pos) = tok.find('@')
            && at_pos > 0
            && tok[at_pos + 1..].contains('.')
            && !tok.contains(' ')
        {
            emails.insert(tok.to_owned());
            continue;
        }
        let digits_only: String = tok.chars().filter(char::is_ascii_digit).collect();
        if !is_iso_date_span(tok)
            && (((tok.starts_with('+') || tok.contains('-'))
                && (7..=15).contains(&digits_only.len()))
                || (digits_only.len() >= 10 && tok.bytes().all(|b| b.is_ascii_digit())))
        {
            phones.insert(tok.to_owned());
        }
    }

    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let start = i;
            while i < bytes.len()
                && (bytes[i].is_ascii_digit() || bytes[i] == b',' || bytes[i] == b'.')
            {
                i += 1;
            }
            if !in_phone_span(start) {
                let raw = text[start..i].trim_end_matches(['.', ',']);
                let clean = raw.replace(',', "");
                if is_plain_number(&clean) {
                    if raw.len() == i - start
                        && (start == 0 || !bytes[start - 1].is_ascii_alphanumeric())
                        && let Some((field, converted)) = normalized_measure(&clean, &text[i..])
                    {
                        unit_numbers.entry(field).or_default().insert(converted);
                    }
                    nums.insert(clean);
                }
            }
        } else {
            i += 1;
        }
    }

    for word in text.split(|c: char| !c.is_ascii_alphanumeric()) {
        if let Some(n) = english_number_word(word) {
            nums.insert(n.to_owned());
            money.insert(n.to_owned());
        }
    }
}

pub(crate) fn detect_explicit_currency(text: &str) -> Option<&'static str> {
    let tokens: Vec<&str> = text
        .split_whitespace()
        .map(|t| {
            t.trim_matches(|c: char| {
                matches!(
                    c,
                    ',' | '.' | ';' | ':' | '!' | '?' | '(' | ')' | '[' | ']' | '\'' | '"'
                )
            })
        })
        .filter(|t| !t.is_empty())
        .collect();
    for (idx, tok) in tokens.iter().enumerate() {
        if let Some((sym, code)) = leading_currency(tok)
            && is_plain_number(&tok[sym.len()..].replace(',', ""))
        {
            return Some(code);
        }
        if let Some((_, code)) = currency_word(tok) {
            let prev_is_num = idx
                .checked_sub(1)
                .is_some_and(|p| is_plain_number(&tokens[p].replace(',', "")));
            let next_is_num = tokens
                .get(idx + 1)
                .is_some_and(|n| is_plain_number(&n.replace(',', "")));
            if prev_is_num || next_is_num {
                return Some(code);
            }
        }
    }
    None
}

fn currency_word(tok: &str) -> Option<(&'static str, &'static str)> {
    match tok.to_ascii_lowercase().as_str() {
        "dollar" | "dollars" | "usd" => Some(("$", "USD")),
        "rupee" | "rupees" | "inr" | "rs" => Some(("₹", "INR")),
        "euro" | "euros" | "eur" => Some(("€", "EUR")),
        "pound" | "pounds" | "gbp" => Some(("£", "GBP")),
        "yen" | "jpy" => Some(("¥", "JPY")),
        _ if tok.len() == 3 && tok.bytes().all(|c| c.is_ascii_uppercase()) => {
            centraid_domain::money::CURRENCIES
                .iter()
                .find(|(code, _)| *code == tok)
                .map(|(code, _)| (*code, *code))
        }
        _ => None,
    }
}

fn leading_currency(tok: &str) -> Option<(&'static str, &'static str)> {
    for (sym, code) in [
        ("₹", "INR"),
        ("$", "USD"),
        ("€", "EUR"),
        ("£", "GBP"),
        ("¥", "JPY"),
    ] {
        if tok.starts_with(sym) {
            return Some((sym, code));
        }
    }
    None
}

fn is_plain_number(s: &str) -> bool {
    !s.is_empty()
        && s.bytes().filter(|b| *b == b'.').count() <= 1
        && !s.starts_with('.')
        && !s.ends_with('.')
        && s.bytes().all(|b| b.is_ascii_digit() || b == b'.')
}

fn english_number_word(word: &str) -> Option<&'static str> {
    match word.to_ascii_lowercase().as_str() {
        "zero" => Some("0"),
        "one" => Some("1"),
        "two" => Some("2"),
        "three" => Some("3"),
        "four" => Some("4"),
        "five" => Some("5"),
        "six" => Some("6"),
        "seven" => Some("7"),
        "eight" => Some("8"),
        "nine" => Some("9"),
        "ten" => Some("10"),
        "eleven" => Some("11"),
        "twelve" => Some("12"),
        "fifteen" => Some("15"),
        "twenty" => Some("20"),
        "thirty" => Some("30"),
        "forty" => Some("40"),
        "fifty" => Some("50"),
        "sixty" => Some("60"),
        "ninety" => Some("90"),
        "hundred" => Some("100"),
        "half" => Some("30"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_workout_units_stay_out_of_unrelated_numbers() {
        let lexed = LexedTurn::extract("5 km, 25min, 1.75 km and 2.5 minutes", &[], None);
        for (field, value) in [
            ("distance_m", "5000"),
            ("distance_m", "1750"),
            ("moving_s", "1500"),
            ("moving_s", "150"),
        ] {
            assert!(lexed.allows_number(field, value));
            assert!(!lexed.allows_number("amount", value));
            assert!(!lexed.contains_number(value));
        }
        assert!(!lexed.allows_number("distance_m", "1500"));
        assert!(!lexed.allows_number("moving_s", "5000"));
        let bare = LexedTurn::extract("5 on 25 December", &[], None);
        assert!(!bare.allows_number("distance_m", "5000"));
        assert!(!bare.allows_number("moving_s", "1500"));
    }

    #[test]
    fn extracts_numbers_money_phones_and_emails_without_date_regexes() {
        let lexed = LexedTurn::extract(
            "what is 18 percent of 2450 and log ₹200 and email ana@example.com or +91-9876543210",
            &["TOTAL: $42.50".to_owned()],
            None,
        );
        assert!(lexed.numbers.contains(&"18".to_owned()));
        assert!(lexed.numbers.contains(&"2450".to_owned()));
        assert!(lexed.numbers.contains(&"42.50".to_owned()));
        assert!(lexed.money.contains(&"₹200".to_owned()));
        assert!(lexed.money.contains(&"$42.50".to_owned()));
        assert!(lexed.emails.contains(&"ana@example.com".to_owned()));
        assert!(lexed.phones.contains(&"+91-9876543210".to_owned()));

        let spaced = LexedTurn::extract("priya changed her number to 98450 11122", &[], None);
        assert!(
            spaced.phones.contains(&"98450 11122".to_owned()),
            "{spaced:?}"
        );
        assert!(!spaced.numbers.contains(&"98450".to_owned()), "{spaced:?}");
        assert!(!spaced.numbers.contains(&"11122".to_owned()), "{spaced:?}");

        let intl = LexedTurn::extract("reach dana on +91 98860 55667 tomorrow", &[], None);
        assert!(
            intl.phones.contains(&"+91 98860 55667".to_owned()),
            "{intl:?}"
        );
        assert!(!intl.numbers.contains(&"98860".to_owned()), "{intl:?}");
        assert!(!intl.numbers.contains(&"55667".to_owned()), "{intl:?}");

        let iso = LexedTurn::extract("on 2026-12-26 log 400", &[], None);
        assert!(iso.phones.is_empty(), "{iso:?}");
        assert!(iso.numbers.contains(&"400".to_owned()), "{iso:?}");
    }

    #[test]
    fn grounds_zero_priority_for_cleared_or_unprioritized_phrases() {
        for phrase in [
            "no priority tasks",
            "clear priority on call dentist",
            "without priority",
            "unprioritized reminders",
            "unprioritised tasks",
        ] {
            let lexed = LexedTurn::extract(phrase, &[], None);
            assert!(lexed.allows_number("priority", "0"), "{phrase}: {lexed:?}");
        }
        let low = LexedTurn::extract("low priority tasks", &[], None);
        assert!(low.allows_number("priority", "7"), "{low:?}");
        assert!(!low.allows_number("priority", "0"), "{low:?}");
    }
}
