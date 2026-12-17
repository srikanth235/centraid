use jiff::civil::{Date, DateTime, Time, Weekday};
use jiff::{ToSpan, Zoned};

use crate::ground::{ExtractedValue, ValueKind};
use crate::state::SessionState;

pub(crate) fn extract_values(
    user_text: &str,
    ocr_lines: &[String],
    state: &SessionState,
    tz: &str,
    now_iso: Option<&str>,
    event_anchor: Option<&str>,
) -> Vec<ExtractedValue> {
    let mut out = Vec::new();
    let mut email_idx = 1usize;
    let mut phone_idx = 1usize;
    let mut money_idx = 1usize;
    let mut date_idx = 1usize;
    let mut num_idx = 1usize;

    let mut texts: Vec<&str> = Vec::with_capacity(1 + ocr_lines.len());
    texts.push(user_text);
    for line in ocr_lines {
        texts.push(line.as_str());
    }

    let anchor_dt = resolve_anchor_datetime(tz, now_iso);
    let focus_date = state.date_focus.as_deref().and_then(parse_iso_date_prefix);
    let event_dt = event_anchor.and_then(parse_iso_datetime_or_date);

    for (text_idx, text) in texts.into_iter().enumerate() {
        let from_ocr = text_idx > 0;
        let mut consumed: Vec<(usize, usize)> = Vec::new();

        for (start, end, raw) in find_emails(text) {
            consumed.push((start, end));
            out.push(ExtractedValue {
                handle: format!("@em{email_idx}"),
                kind: ValueKind::Email,
                raw: raw.to_owned(),
                normalized: raw.to_ascii_lowercase(),
                from_prior_reply: false,
                from_ocr,
            });
            email_idx += 1;
        }

        for (start, end, raw, norm) in find_money(text, &consumed) {
            consumed.push((start, end));
            out.push(ExtractedValue {
                handle: format!("@m{money_idx}"),
                kind: ValueKind::Money,
                raw,
                normalized: norm,
                from_prior_reply: false,
                from_ocr,
            });
            money_idx += 1;
        }

        for (start, end, raw, norm) in find_dates_and_times(
            text,
            anchor_dt,
            focus_date,
            state.date_focus.as_deref(),
            event_dt,
            &consumed,
        ) {
            consumed.push((start, end));
            out.push(ExtractedValue {
                handle: format!("@d{date_idx}"),
                kind: ValueKind::Date,
                raw,
                normalized: norm,
                from_prior_reply: false,
                from_ocr,
            });
            date_idx += 1;
        }

        for (start, end, raw, norm) in find_phones(text, &consumed) {
            consumed.push((start, end));
            out.push(ExtractedValue {
                handle: format!("@p{phone_idx}"),
                kind: ValueKind::Phone,
                raw,
                normalized: norm,
                from_prior_reply: false,
                from_ocr,
            });
            phone_idx += 1;
        }

        for (start, end, raw, norm) in find_numbers(text, &consumed) {
            consumed.push((start, end));
            out.push(ExtractedValue {
                handle: format!("@n{num_idx}"),
                kind: ValueKind::Number,
                raw,
                normalized: norm,
                from_prior_reply: false,
                from_ocr,
            });
            num_idx += 1;
        }
    }

    for prev in &state.prev_money {
        out.push(ExtractedValue {
            handle: format!("@m{money_idx}"),
            kind: ValueKind::Money,
            raw: prev.clone(),
            normalized: prev.clone(),
            from_prior_reply: true,
            from_ocr: false,
        });
        money_idx += 1;
    }

    out
}

pub(crate) fn prior_money(text: &str) -> Vec<String> {
    find_money(text, &[])
        .into_iter()
        .map(|(_, _, _, normalized)| normalized)
        .collect()
}

fn overlaps(start: usize, end: usize, spans: &[(usize, usize)]) -> bool {
    spans.iter().any(|(s, e)| start < *e && end > *s)
}

fn find_emails(text: &str) -> Vec<(usize, usize, &str)> {
    let mut found = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'@' {
            let mut start = i;
            while start > 0 && is_email_local(bytes[start - 1]) {
                start -= 1;
            }
            let mut end = i + 1;
            while end < bytes.len() && is_email_domain(bytes[end]) {
                end += 1;
            }
            while end > i + 1 && matches!(bytes[end - 1], b'.' | b',' | b';' | b')') {
                end -= 1;
            }
            if start < i && end > i + 3 {
                let candidate = &text[start..end];
                let domain = &text[i + 1..end];
                if domain.contains('.') && !domain.starts_with('.') && !domain.ends_with('.') {
                    found.push((start, end, candidate));
                    i = end;
                    continue;
                }
            }
        }
        i += 1;
    }
    found
}

fn is_email_local(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'%' | b'+' | b'-')
}

fn is_email_domain(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-')
}

fn currency_word(word: &str) -> Option<String> {
    let lower = word.to_ascii_lowercase();
    let code = match lower.as_str() {
        "usd" | "dollar" | "dollars" | "buck" | "bucks" => "USD",
        "eur" | "euro" | "euros" => "EUR",
        "gbp" | "pound" | "pounds" => "GBP",
        "inr" | "rupee" | "rupees" => "INR",
        "jpy" | "yen" => "JPY",
        "cad" | "aud" | "cny" | "chf" | "nzd" | "sgd" | "hkd" | "aed" | "sar" => {
            return Some(lower.to_ascii_uppercase());
        }
        _ if word.len() == 3 && word.bytes().all(|b| b.is_ascii_uppercase()) => word,
        _ if word.len() == 3
            && centraid_domain::money::minor_units(&word.to_ascii_uppercase()) != 2 =>
        {
            return Some(word.to_ascii_uppercase());
        }
        _ => return None,
    };
    Some(code.to_owned())
}

fn currency_symbol(ch: char) -> Option<&'static str> {
    match ch {
        '$' => Some("USD"),
        '€' => Some("EUR"),
        '£' => Some("GBP"),
        '₹' => Some("INR"),
        '₩' => Some("KRW"),
        _ => None,
    }
}

fn exact_amount(raw: &str, currency: &str, negative: bool) -> Option<String> {
    let places = usize::from(centraid_domain::money::minor_units(currency));
    let (mut integer, mut fraction) = raw.split_once('.').unwrap_or((raw, ""));
    if !raw.contains('.') && raw.matches(',').count() == 1 && places > 0 {
        let (left, right) = raw.split_once(',')?;
        if !right.is_empty() && right.len() <= places && right.len() != 3 {
            integer = left;
            fraction = right;
        }
    }
    let groups: Vec<_> = integer.split(',').collect();
    if groups.len() > 1 {
        let after_first = &groups[1..];
        let western = after_first.iter().all(|g| g.len() == 3);
        let indian = currency == "INR"
            && groups[0].len() <= 2
            && after_first.last().is_some_and(|g| g.len() == 3)
            && after_first[..after_first.len() - 1]
                .iter()
                .all(|g| g.len() == 2);
        if groups[0].is_empty() || groups[0].len() > 3 || (!western && !indian) {
            return None;
        }
    }
    if !groups.iter().all(|g| g.bytes().all(|c| c.is_ascii_digit()))
        || !fraction.bytes().all(|c| c.is_ascii_digit())
        || fraction.len() > places
        || (integer.is_empty() && fraction.is_empty())
    {
        return None;
    }
    let whole = groups.concat();
    let whole = whole.trim_start_matches('0');
    let whole = if whole.is_empty() { "0" } else { whole };
    let sign = if negative { "-" } else { "" };
    if places == 0 {
        Some(format!("{sign}{whole} {currency}"))
    } else {
        Some(format!("{sign}{whole}.{fraction:0<places$} {currency}"))
    }
}

fn find_money(text: &str, consumed: &[(usize, usize)]) -> Vec<(usize, usize, String, String)> {
    let mut found = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if !(bytes[i].is_ascii_digit()
            || bytes[i] == b'.' && bytes.get(i + 1).is_some_and(u8::is_ascii_digit))
        {
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len() && (bytes[i].is_ascii_digit() || matches!(bytes[i], b'.' | b',')) {
            i += 1;
        }
        let number_end = text[..i].trim_end_matches(['.', ',']).len();
        if text[..start]
            .chars()
            .next_back()
            .is_some_and(char::is_alphanumeric)
        {
            continue;
        }
        let before = text[..start].trim_end();
        let before_currency = before.trim_end_matches(['+', '-']).trim_end();
        let mut negative = before.ends_with('-');
        let prefix = before_currency.chars().next_back().and_then(|ch| {
            if let Some(code) = currency_symbol(ch) {
                return Some((before_currency.len() - ch.len_utf8(), code.to_owned()));
            }
            let begin = before_currency
                .trim_end_matches(|c: char| c.is_ascii_alphabetic())
                .len();
            let word = &before_currency[begin..];
            (!word.is_empty())
                .then(|| currency_word(word))
                .flatten()
                .map(|code| (begin, code))
        });
        let after = text[number_end..].trim_start();
        let after_start = text.len() - after.len();
        let suffix = after.chars().next().and_then(|ch| {
            if let Some(code) = currency_symbol(ch) {
                return Some((after_start + ch.len_utf8(), code.to_owned()));
            }
            let len = after.bytes().take_while(u8::is_ascii_alphabetic).count();
            currency_word(&after[..len]).map(|code| (after_start + len, code))
        });
        let implicit_usd = if prefix.is_none() && suffix.is_none() {
            let prev_word_begin = before_currency
                .trim_end_matches(|c: char| c.is_ascii_alphabetic())
                .len();
            let prev_word = before_currency[prev_word_begin..].to_ascii_lowercase();
            let after_word_len = after.bytes().take_while(u8::is_ascii_alphabetic).count();
            let after_word = after[..after_word_len].to_ascii_lowercase();
            let looks_like_unit_or_time = matches!(
                after_word.as_str(),
                "am" | "pm"
                    | "km"
                    | "mi"
                    | "miles"
                    | "mile"
                    | "min"
                    | "mins"
                    | "minutes"
                    | "hr"
                    | "hrs"
                    | "hour"
                    | "hours"
                    | "kg"
                    | "lb"
                    | "lbs"
                    | "days"
                    | "day"
                    | "ml"
                    | "oz"
                    | "pages"
            ) || after.starts_with([':', '%']);
            !looks_like_unit_or_time
                && matches!(
                    prev_word.as_str(),
                    "spent" | "blew" | "paid" | "dropped" | "cost" | "costs" | "charged" | "tipped"
                )
        } else {
            false
        };
        let (mut span_start, span_end, currency) = match (prefix, suffix) {
            (Some((s, code)), Some((e, end_code))) if code == end_code => (s, e, code),
            (Some((s, code)), _) => (s, number_end, code),
            (None, Some((e, code))) => (
                if before.ends_with(['+', '-']) {
                    before.len() - 1
                } else {
                    start
                },
                e,
                code,
            ),
            (None, None) if implicit_usd => (start, number_end, "USD".to_owned()),
            _ => continue,
        };
        if let Some(sign) = text[..span_start]
            .chars()
            .next_back()
            .filter(|c| matches!(c, '+' | '-'))
        {
            negative |= sign == '-';
            span_start -= sign.len_utf8();
        }
        if !overlaps(span_start, span_end, consumed)
            && let Some(normalized) = exact_amount(&text[start..number_end], &currency, negative)
        {
            found.push((
                span_start,
                span_end,
                text[span_start..span_end].to_owned(),
                normalized,
            ));
            i = span_end;
        }
    }
    found
}

fn resolve_anchor_datetime(tz: &str, now_iso: Option<&str>) -> DateTime {
    if let Some(iso) = now_iso
        && let Some(dt) = parse_iso_datetime_or_date(iso)
    {
        return dt;
    }
    if let Ok(zoned) = Zoned::now().in_tz(tz) {
        return zoned.datetime();
    }
    Zoned::now().datetime()
}

fn parse_iso_date_prefix(s: &str) -> Option<Date> {
    if s.len() < 10 {
        return None;
    }
    let y: i16 = s.get(0..4)?.parse().ok()?;
    if s.as_bytes().get(4) != Some(&b'-') || s.as_bytes().get(7) != Some(&b'-') {
        return None;
    }
    let m: i8 = s.get(5..7)?.parse().ok()?;
    let d: i8 = s.get(8..10)?.parse().ok()?;
    Date::new(y, m, d).ok()
}

fn parse_iso_datetime_or_date(s: &str) -> Option<DateTime> {
    let date = parse_iso_date_prefix(s)?;
    if s.len() >= 16 && matches!(s.as_bytes().get(10), Some(b'T' | b' ')) {
        let hh: i8 = s.get(11..13)?.parse().ok()?;
        let mm: i8 = s.get(14..16)?.parse().ok()?;
        if let Ok(t) = Time::new(hh, mm, 0, 0) {
            return Some(date.to_datetime(t));
        }
    }
    Some(date.to_datetime(Time::new(9, 0, 0, 0).expect("valid time")))
}

fn find_dates_and_times(
    text: &str,
    anchor: DateTime,
    focus_date: Option<Date>,
    focus_raw: Option<&str>,
    event_dt: Option<DateTime>,
    consumed: &[(usize, usize)],
) -> Vec<(usize, usize, String, String)> {
    let mut found: Vec<(usize, usize, String, String)> = Vec::new();
    let mut bare_time_starts: Vec<usize> = Vec::new();
    let lower = text.to_ascii_lowercase();
    let bytes = text.as_bytes();

    let mut i = 0;
    while i + 10 <= bytes.len() {
        if bytes[i].is_ascii_digit()
            && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric())
            && bytes[i + 4] == b'-'
            && bytes[i + 7] == b'-'
        {
            let mut end = i + 10;
            if end + 6 <= bytes.len()
                && bytes[end] == b'T'
                && bytes[end + 3] == b':'
                && bytes[end + 1].is_ascii_digit()
                && bytes[end + 2].is_ascii_digit()
                && bytes[end + 4].is_ascii_digit()
                && bytes[end + 5].is_ascii_digit()
            {
                end += 6;
            }
            if !overlaps(i, end, consumed)
                && text.get(i..end).and_then(parse_iso_date_prefix).is_some()
            {
                let raw = text[i..end].to_owned();
                found.push((i, end, raw.clone(), raw));
                i = end;
                continue;
            }
        }
        i += 1;
    }

    let ref_date = event_dt
        .map(DateTime::date)
        .or(focus_date)
        .unwrap_or_else(|| anchor.date());
    let ref_dt = event_dt.unwrap_or_else(|| {
        focus_date.map_or(anchor, |d| {
            d.to_datetime(Time::new(9, 0, 0, 0).expect("valid time"))
        })
    });

    let rel_phrases: Vec<(&str, i64)> = vec![
        ("the next day", 1),
        ("next day", 1),
        ("that day", 0),
        ("this afternoon", 0),
        ("this morning", 0),
        ("this evening", 0),
        ("tomorrow", 1),
        ("tmrw", 1),
        ("tmr", 1),
        ("tonight", 0),
        ("last night", -1),
        ("yesterday", -1),
        ("today", 0),
        ("overdue", 0),
    ];

    for (phrase, days_offset) in rel_phrases {
        let mut search_from = 0;
        while let Some(pos) = lower[search_from..].find(phrase) {
            let start = search_from + pos;
            let end = start + phrase.len();
            let left_ok = lower[..start]
                .chars()
                .next_back()
                .is_none_or(|c| !c.is_alphanumeric());
            let right_ok = lower[end..]
                .chars()
                .next()
                .is_none_or(|c| !c.is_alphanumeric());
            if left_ok
                && right_ok
                && !overlaps(start, end, consumed)
                && !found.iter().any(|(s, e, _, _)| start < *e && end > *s)
            {
                let base = if phrase == "that day" || phrase.contains("next day") {
                    ref_date
                } else {
                    anchor.date()
                };
                if let Ok(resolved) = base.checked_add(days_offset.days()) {
                    let norm = match phrase {
                        "this morning" => format!("{resolved}T06:00..{resolved}T12:00"),
                        "this afternoon" => format!("{resolved}T12:00..{resolved}T17:00"),
                        "this evening" => format!("{resolved}T17:00..{resolved}T21:00"),
                        "tonight" | "last night" => format!("{resolved}T20:00"),
                        _ => resolved.to_string(),
                    };
                    found.push((start, end, text[start..end].to_owned(), norm));
                }
            }
            search_from = end;
        }
    }

    // Bare day-of-month ordinals: "on the 1st", "the 15th", "by the 23rd" -> next upcoming occurrence.
    {
        let mut search_from = 0;
        while let Some(pos) = lower[search_from..].find("the ") {
            let phrase_start = search_from + pos;
            let left_ok = phrase_start == 0
                || !lower[..phrase_start]
                    .chars()
                    .next_back()
                    .is_some_and(char::is_alphanumeric);
            let num_start = phrase_start + 4;
            let rest = &lower[num_start..];
            let digit_len = rest.bytes().take_while(u8::is_ascii_digit).count();
            if left_ok && (1..=2).contains(&digit_len) {
                let after_digits = &rest[digit_len..];
                let ord_suffix = ["st", "nd", "rd", "th"]
                    .iter()
                    .find(|suf| after_digits.starts_with(*suf));
                if let Some(suf) = ord_suffix {
                    let end = num_start + digit_len + suf.len();
                    let right_ok = lower[end..]
                        .chars()
                        .next()
                        .is_none_or(|c| !c.is_alphanumeric());
                    let before_ctx = lower[..phrase_start].trim_end();
                    let after_ctx = lower[end..].trim_start();
                    // Avoid matching "the 1st floor", "the 2nd item", "the 3rd time", etc.
                    let followed_by_noun = [
                        "floor", "item", "one", "time", "person", "place", "option", "choice",
                        "page", "note", "task", "event", "photo", "row", "line", "result",
                    ]
                    .iter()
                    .any(|noun| {
                        after_ctx.starts_with(noun)
                            && after_ctx[noun.len()..]
                                .chars()
                                .next()
                                .is_none_or(|c| !c.is_alphanumeric())
                    });
                    let preceded_by_date_prep = before_ctx.ends_with("on")
                        || before_ctx.ends_with("by")
                        || before_ctx.ends_with("for")
                        || before_ctx.ends_with("until")
                        || before_ctx.ends_with("from")
                        || before_ctx.ends_with("every")
                        || before_ctx.ends_with("due");
                    if right_ok
                        && !followed_by_noun
                        && (preceded_by_date_prep
                            || after_ctx.is_empty()
                            || after_ctx.starts_with("of"))
                        && let Ok(day_num) = rest[..digit_len].parse::<i8>()
                        && (1..=31).contains(&day_num)
                        && !overlaps(phrase_start, end, consumed)
                        && !found
                            .iter()
                            .any(|(s, e, _, _)| phrase_start < *e && end > *s)
                    {
                        let today = anchor.date();
                        let (mut y, mut m) = (today.year(), today.month());
                        let target = if day_num >= today.day() {
                            jiff::civil::date(
                                y,
                                m,
                                day_num.min(jiff::civil::date(y, m, 1).days_in_month()),
                            )
                        } else {
                            if m == 12 {
                                y += 1;
                                m = 1;
                            } else {
                                m += 1;
                            }
                            jiff::civil::date(
                                y,
                                m,
                                day_num.min(jiff::civil::date(y, m, 1).days_in_month()),
                            )
                        };
                        found.push((
                            phrase_start,
                            end,
                            text[phrase_start..end].to_owned(),
                            target.to_string(),
                        ));
                    }
                }
            }
            search_from = num_start;
        }
    }

    if let Some(raw_focus) = focus_raw {
        let focus_month = (raw_focus.len() >= 7
            && raw_focus.as_bytes().get(4) == Some(&b'-')
            && raw_focus[..4].bytes().all(|b| b.is_ascii_digit())
            && raw_focus[5..7].bytes().all(|b| b.is_ascii_digit()))
        .then(|| raw_focus[..7].to_owned());
        for (phrase, kind) in [
            ("that same month", "month"),
            ("same month", "month"),
            ("that same day", "day"),
            ("same day", "day"),
            ("that same week", "week"),
            ("same week", "week"),
        ] {
            let mut search_from = 0;
            while let Some(pos) = lower[search_from..].find(phrase) {
                let start = search_from + pos;
                let end = start + phrase.len();
                let left_ok = start == 0 || !lower.as_bytes()[start - 1].is_ascii_alphanumeric();
                let right_ok = end == lower.len() || !lower.as_bytes()[end].is_ascii_alphanumeric();
                if left_ok
                    && right_ok
                    && !overlaps(start, end, consumed)
                    && !found.iter().any(|(s, e, _, _)| start < *e && end > *s)
                {
                    let norm = match kind {
                        "month" => focus_month.clone(),
                        "day" => focus_date.map(|d| d.to_string()),
                        "week" => focus_date.map(|d| {
                            let off = i64::from(match d.weekday() {
                                Weekday::Monday => 0,
                                Weekday::Tuesday => 1,
                                Weekday::Wednesday => 2,
                                Weekday::Thursday => 3,
                                Weekday::Friday => 4,
                                Weekday::Saturday => 5,
                                Weekday::Sunday => 6,
                            });
                            let ws = d.checked_add((-off).days()).unwrap_or(d);
                            let we = ws.checked_add(6i64.days()).unwrap_or(d);
                            format!("{ws}..{we}")
                        }),
                        _ => None,
                    };
                    if let Some(n) = norm {
                        found.push((start, end, text[start..end].to_owned(), n));
                    }
                }
                search_from = end;
            }
        }
    }

    let today = anchor.date();
    let monday_offset = i64::from(match today.weekday() {
        Weekday::Monday => 0,
        Weekday::Tuesday => 1,
        Weekday::Wednesday => 2,
        Weekday::Thursday => 3,
        Weekday::Friday => 4,
        Weekday::Saturday => 5,
        Weekday::Sunday => 6,
    });
    let week_start = today.checked_add((-monday_offset).days()).unwrap_or(today);
    let week_end = week_start.checked_add(6i64.days()).unwrap_or(today);
    let week_range = |delta_weeks: i64| -> String {
        let s = week_start
            .checked_add((delta_weeks * 7).days())
            .unwrap_or(week_start);
        let e = week_end
            .checked_add((delta_weeks * 7).days())
            .unwrap_or(week_end);
        format!("{s}..{e}")
    };
    let sat = week_start.checked_add(5i64.days()).unwrap_or(today);
    let sun = week_start.checked_add(6i64.days()).unwrap_or(today);
    let next_sat = sat.checked_add(7i64.days()).unwrap_or(sat);
    let next_sun = sun.checked_add(7i64.days()).unwrap_or(sun);
    let past_week_start = today.checked_add((-6i64).days()).unwrap_or(today);
    let period_phrases: [(&str, String); 12] = [
        ("last month", shift_month_iso(today, -1)),
        (
            "this month",
            format!("{:04}-{:02}", today.year(), today.month()),
        ),
        ("next month", shift_month_iso(today, 1)),
        ("last week", week_range(-1)),
        ("this week", week_range(0)),
        ("next week", week_range(1)),
        ("the past week", format!("{past_week_start}..{today}")),
        ("past week", format!("{past_week_start}..{today}")),
        ("next weekend", format!("{next_sat}..{next_sun}")),
        ("this weekend", format!("{sat}..{sun}")),
        ("the weekend", format!("{sat}..{sun}")),
        ("weekend", format!("{sat}..{sun}")),
    ];
    for (phrase, norm) in period_phrases {
        let mut search_from = 0;
        while let Some(pos) = lower[search_from..].find(phrase) {
            let start = search_from + pos;
            let end = start + phrase.len();
            let left_ok = start == 0 || !lower.as_bytes()[start - 1].is_ascii_alphanumeric();
            let right_ok = end == lower.len() || !lower.as_bytes()[end].is_ascii_alphanumeric();
            let bare_weekend_title = phrase == "weekend"
                && (preceded_by_naming_keyword(&lower[..start])
                    || lower[end..].trim_start().starts_with("in "));
            if left_ok
                && right_ok
                && !bare_weekend_title
                && !overlaps(start, end, consumed)
                && !found.iter().any(|(s, e, _, _)| start < *e && end > *s)
            {
                found.push((start, end, text[start..end].to_owned(), norm.clone()));
            }
            search_from = end;
        }
    }

    for prefix in ["last ", "past "] {
        let mut search_from = 0;
        let bytes = lower.as_bytes();
        while let Some(pos) = lower[search_from..].find(prefix) {
            let start = search_from + pos;
            let left_ok = start == 0 || !bytes[start - 1].is_ascii_alphanumeric();
            let mut cursor = start + prefix.len();
            while cursor < bytes.len() && bytes[cursor] == b' ' {
                cursor += 1;
            }
            let dig_start = cursor;
            while cursor < bytes.len() && bytes[cursor].is_ascii_digit() {
                cursor += 1;
            }
            if left_ok
                && dig_start < cursor
                && let Ok(n) = lower[dig_start..cursor].parse::<u16>()
                && (1..=366).contains(&n)
            {
                while cursor < bytes.len() && bytes[cursor] == b' ' {
                    cursor += 1;
                }
                let rest = &lower[cursor..];
                for unit in ["nights", "night", "days", "day", "weeks", "week"] {
                    if rest.starts_with(unit) {
                        let end = cursor + unit.len();
                        let right_ok = end == bytes.len() || !bytes[end].is_ascii_alphanumeric();
                        if right_ok
                            && !overlaps(start, end, consumed)
                            && !found.iter().any(|(s, e, _, _)| start < *e && end > *s)
                        {
                            let span_days = if unit.starts_with("week") {
                                i64::from(n) * 7
                            } else {
                                i64::from(n)
                            };
                            let begin = today
                                .checked_add((-(span_days - 1)).days())
                                .unwrap_or(today);
                            found.push((
                                start,
                                end,
                                text[start..end].to_owned(),
                                format!("{begin}..{today}"),
                            ));
                        }
                        break;
                    }
                }
            }
            search_from = start + prefix.len();
        }
    }

    find_named_months(text, &lower, today, consumed, &mut found);

    let in_base = event_dt.unwrap_or(anchor);
    for (phrase, mins, is_time) in [
        ("in half an hour", 30i64, true),
        ("in an hour", 60i64, true),
        ("in a minute", 1i64, true),
        ("in a min", 1i64, true),
        ("in a day", 1i64, false),
    ] {
        let mut search_from = 0;
        while let Some(pos) = lower[search_from..].find(phrase) {
            let start = search_from + pos;
            let end = start + phrase.len();
            let left_ok = start == 0 || !lower.as_bytes()[start - 1].is_ascii_alphanumeric();
            let right_ok = end == lower.len() || !lower.as_bytes()[end].is_ascii_alphanumeric();
            if left_ok
                && right_ok
                && !overlaps(start, end, consumed)
                && !found.iter().any(|(s, e, _, _)| start < *e && end > *s)
            {
                if is_time {
                    if let Ok(shifted) = in_base.checked_add(mins.minutes()) {
                        let norm = format!(
                            "{}T{:02}:{:02}",
                            shifted.date(),
                            shifted.hour(),
                            shifted.minute()
                        );
                        found.push((start, end, text[start..end].to_owned(), norm));
                    }
                } else if let Ok(shifted) = in_base.date().checked_add(mins.days()) {
                    found.push((start, end, text[start..end].to_owned(), shifted.to_string()));
                }
            }
            search_from = end;
        }
    }

    for (unit, multiplier, is_time) in [
        ("hours", 60i64, true),
        ("hour", 60i64, true),
        ("hrs", 60i64, true),
        ("hr", 60i64, true),
        ("minutes", 1i64, true),
        ("minute", 1i64, true),
        ("mins", 1i64, true),
        ("min", 1i64, true),
        ("days", 1i64, false),
        ("day", 1i64, false),
    ] {
        let mut pos = 0;
        while let Some(hit) = lower[pos..].find(unit) {
            let unit_start = pos + hit;
            let unit_end = unit_start + unit.len();
            let right_ok =
                unit_end == lower.len() || !lower.as_bytes()[unit_end].is_ascii_alphanumeric();
            if right_ok && unit_start > 0 && lower.as_bytes()[unit_start - 1].is_ascii_whitespace()
            {
                let prefix = lower[..unit_start].trim_end();
                let num_start = prefix
                    .rfind(|c: char| !c.is_ascii_digit())
                    .map_or(0, |p| p + 1);
                if num_start < prefix.len()
                    && let Ok(n) = prefix[num_start..].parse::<i64>()
                {
                    let before_num = lower[..num_start].trim_end();
                    if before_num.ends_with("in") {
                        let in_start = before_num.len() - 2;
                        let in_left_ok = in_start == 0
                            || !lower.as_bytes()[in_start - 1].is_ascii_alphanumeric();
                        let after_in_ws = lower[in_start + 2..num_start]
                            .chars()
                            .all(char::is_whitespace);
                        if in_left_ok
                            && after_in_ws
                            && !overlaps(in_start, unit_end, consumed)
                            && !found
                                .iter()
                                .any(|(s, e, _, _)| in_start < *e && unit_end > *s)
                        {
                            if is_time {
                                if let Ok(shifted) = in_base.checked_add((n * multiplier).minutes())
                                {
                                    let norm = format!(
                                        "{}T{:02}:{:02}",
                                        shifted.date(),
                                        shifted.hour(),
                                        shifted.minute()
                                    );
                                    found.push((
                                        in_start,
                                        unit_end,
                                        text[in_start..unit_end].to_owned(),
                                        norm,
                                    ));
                                }
                            } else if let Ok(shifted) =
                                in_base.date().checked_add((n * multiplier).days())
                            {
                                found.push((
                                    in_start,
                                    unit_end,
                                    text[in_start..unit_end].to_owned(),
                                    shifted.to_string(),
                                ));
                            }
                        }
                    }
                }
            }
            pos = unit_end;
        }
    }

    for (unit, multiplier_mins) in [
        ("hours later", 60i64),
        ("hour later", 60i64),
        ("minutes later", 1i64),
        ("minute later", 1i64),
        ("mins later", 1i64),
    ] {
        let mut pos = 0;
        while let Some(hit) = lower[pos..].find(unit) {
            let unit_start = pos + hit;
            let unit_end = unit_start + unit.len();
            let prefix = lower[..unit_start].trim_end();
            let num_start = prefix
                .rfind(|c: char| !c.is_ascii_digit())
                .map_or(0, |p| p + 1);
            if num_start < prefix.len()
                && let Ok(n) = prefix[num_start..].parse::<i64>()
                && !overlaps(num_start, unit_end, consumed)
                && !found
                    .iter()
                    .any(|(s, e, _, _)| num_start < *e && unit_end > *s)
                && let Ok(shifted) = ref_dt.checked_add((n * multiplier_mins).minutes())
            {
                let norm = format!(
                    "{}T{:02}:{:02}",
                    shifted.date(),
                    shifted.hour(),
                    shifted.minute()
                );
                found.push((
                    num_start,
                    unit_end,
                    text[num_start..unit_end].to_owned(),
                    norm,
                ));
            }
            pos = unit_end;
        }
    }

    for (suffix, is_month, mult, use_ref) in [
        ("days ago", false, -1i64, false),
        ("day ago", false, -1i64, false),
        ("weeks ago", false, -7i64, false),
        ("week ago", false, -7i64, false),
        ("months ago", true, -1i64, false),
        ("month ago", true, -1i64, false),
        ("days earlier", false, -1i64, true),
        ("day earlier", false, -1i64, true),
        ("days before", false, -1i64, true),
        ("day before", false, -1i64, true),
        ("weeks earlier", false, -7i64, true),
        ("week earlier", false, -7i64, true),
    ] {
        let mut pos = 0;
        while let Some(hit) = lower[pos..].find(suffix) {
            let unit_start = pos + hit;
            let unit_end = unit_start + suffix.len();
            let right_ok =
                unit_end == lower.len() || !lower.as_bytes()[unit_end].is_ascii_alphanumeric();
            if right_ok && unit_start > 0 && lower.as_bytes()[unit_start - 1].is_ascii_whitespace()
            {
                let prefix = lower[..unit_start].trim_end();
                let tok_start = prefix
                    .rfind(|c: char| !c.is_ascii_alphanumeric())
                    .map_or(0, |p| p + 1);
                if tok_start < prefix.len()
                    && let Some(n) = parse_small_count(&prefix[tok_start..])
                    && !overlaps(tok_start, unit_end, consumed)
                    && !found
                        .iter()
                        .any(|(s, e, _, _)| tok_start < *e && unit_end > *s)
                {
                    let base = if use_ref { ref_date } else { anchor.date() };
                    let norm = if is_month {
                        Some(shift_month_iso(base, (n * mult) as i32))
                    } else {
                        base.checked_add((n * mult).days())
                            .ok()
                            .map(|d| d.to_string())
                    };
                    if let Some(norm) = norm {
                        found.push((
                            tok_start,
                            unit_end,
                            text[tok_start..unit_end].to_owned(),
                            norm,
                        ));
                    }
                }
            }
            pos = unit_end;
        }
    }

    for lead in ["go back ", "back "] {
        let mut pos = 0;
        while let Some(hit) = lower[pos..].find(lead) {
            let start = pos + hit;
            let left_ok = start == 0 || !lower.as_bytes()[start - 1].is_ascii_alphanumeric();
            if left_ok {
                let rest = &lower[start + lead.len()..];
                let mut parts = rest.split_whitespace();
                if let (Some(num_tok), Some(unit_raw)) = (parts.next(), parts.next())
                    && let Some(n) = parse_small_count(num_tok)
                {
                    let unit_clean = unit_raw.trim_end_matches(|c: char| !c.is_ascii_alphabetic());
                    let step = match unit_clean {
                        "day" | "days" => Some((false, -n)),
                        "week" | "weeks" => Some((false, -n * 7)),
                        "month" | "months" => Some((true, -n)),
                        _ => None,
                    };
                    if let Some((is_month, delta)) = step {
                        let unit_ptr = unit_raw.as_ptr() as usize - lower.as_ptr() as usize;
                        let end = unit_ptr + unit_clean.len();
                        if !overlaps(start, end, consumed)
                            && !found.iter().any(|(s, e, _, _)| start < *e && end > *s)
                        {
                            let norm = if is_month {
                                Some(shift_month_iso(ref_date, delta as i32))
                            } else {
                                ref_date
                                    .checked_add(delta.days())
                                    .ok()
                                    .map(|d| d.to_string())
                            };
                            if let Some(norm) = norm {
                                found.push((start, end, text[start..end].to_owned(), norm));
                            }
                        }
                    }
                }
            }
            pos = start + lead.len();
        }
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum WdMode {
        NextWeek,
        ThisWeek,
        Bare,
    }
    let next_week_start = week_start.checked_add(7i64.days()).unwrap_or(today);
    for (mode, name, wd) in [
        (WdMode::NextWeek, "next monday", Weekday::Monday),
        (WdMode::NextWeek, "next tuesday", Weekday::Tuesday),
        (WdMode::NextWeek, "next wednesday", Weekday::Wednesday),
        (WdMode::NextWeek, "next thursday", Weekday::Thursday),
        (WdMode::NextWeek, "next friday", Weekday::Friday),
        (WdMode::NextWeek, "next saturday", Weekday::Saturday),
        (WdMode::NextWeek, "next sunday", Weekday::Sunday),
        (WdMode::NextWeek, "next thurs", Weekday::Thursday),
        (WdMode::NextWeek, "next thur", Weekday::Thursday),
        (WdMode::NextWeek, "next tues", Weekday::Tuesday),
        (WdMode::NextWeek, "next mon", Weekday::Monday),
        (WdMode::NextWeek, "next tue", Weekday::Tuesday),
        (WdMode::NextWeek, "next wed", Weekday::Wednesday),
        (WdMode::NextWeek, "next thu", Weekday::Thursday),
        (WdMode::NextWeek, "next fri", Weekday::Friday),
        (WdMode::NextWeek, "next sat", Weekday::Saturday),
        (WdMode::NextWeek, "next sun", Weekday::Sunday),
        (WdMode::ThisWeek, "this monday", Weekday::Monday),
        (WdMode::ThisWeek, "this tuesday", Weekday::Tuesday),
        (WdMode::ThisWeek, "this wednesday", Weekday::Wednesday),
        (WdMode::ThisWeek, "this thursday", Weekday::Thursday),
        (WdMode::ThisWeek, "this friday", Weekday::Friday),
        (WdMode::ThisWeek, "this saturday", Weekday::Saturday),
        (WdMode::ThisWeek, "this sunday", Weekday::Sunday),
        (WdMode::ThisWeek, "this thurs", Weekday::Thursday),
        (WdMode::ThisWeek, "this thur", Weekday::Thursday),
        (WdMode::ThisWeek, "this tues", Weekday::Tuesday),
        (WdMode::ThisWeek, "this mon", Weekday::Monday),
        (WdMode::ThisWeek, "this tue", Weekday::Tuesday),
        (WdMode::ThisWeek, "this wed", Weekday::Wednesday),
        (WdMode::ThisWeek, "this thu", Weekday::Thursday),
        (WdMode::ThisWeek, "this fri", Weekday::Friday),
        (WdMode::ThisWeek, "this sat", Weekday::Saturday),
        (WdMode::ThisWeek, "this sun", Weekday::Sunday),
        (WdMode::Bare, "monday", Weekday::Monday),
        (WdMode::Bare, "tuesday", Weekday::Tuesday),
        (WdMode::Bare, "wednesday", Weekday::Wednesday),
        (WdMode::Bare, "thursday", Weekday::Thursday),
        (WdMode::Bare, "friday", Weekday::Friday),
        (WdMode::Bare, "saturday", Weekday::Saturday),
        (WdMode::Bare, "sunday", Weekday::Sunday),
        (WdMode::Bare, "thurs", Weekday::Thursday),
        (WdMode::Bare, "thur", Weekday::Thursday),
        (WdMode::Bare, "tues", Weekday::Tuesday),
        (WdMode::Bare, "mon", Weekday::Monday),
        (WdMode::Bare, "tue", Weekday::Tuesday),
        (WdMode::Bare, "wed", Weekday::Wednesday),
        (WdMode::Bare, "thu", Weekday::Thursday),
        (WdMode::Bare, "fri", Weekday::Friday),
        (WdMode::Bare, "sat", Weekday::Saturday),
        (WdMode::Bare, "sun", Weekday::Sunday),
    ] {
        let mut search_from = 0;
        while let Some(pos) = lower[search_from..].find(name) {
            let start = search_from + pos;
            let end = start + name.len();
            let left_ok = start == 0 || !lower.as_bytes()[start - 1].is_ascii_alphanumeric();
            let right_ok = end == lower.len() || !lower.as_bytes()[end].is_ascii_alphanumeric();
            if left_ok
                && right_ok
                && !overlaps(start, end, consumed)
                && !found.iter().any(|(s, e, _, _)| start < *e && end > *s)
                && (mode != WdMode::Bare || !preceded_by_naming_keyword(&lower[..start]))
            {
                let d = if mode == WdMode::NextWeek {
                    let wd_offset = i64::from(match wd {
                        Weekday::Monday => 0,
                        Weekday::Tuesday => 1,
                        Weekday::Wednesday => 2,
                        Weekday::Thursday => 3,
                        Weekday::Friday => 4,
                        Weekday::Saturday => 5,
                        Weekday::Sunday => 6,
                    });
                    next_week_start
                        .checked_add(wd_offset.days())
                        .unwrap_or(today)
                } else {
                    let mut upcoming = anchor.date();
                    for step in 1..=7i64 {
                        if let Ok(cand) = upcoming.checked_add(step.days())
                            && cand.weekday() == wd
                        {
                            upcoming = cand;
                            break;
                        }
                    }
                    upcoming
                };
                found.push((start, end, text[start..end].to_owned(), d.to_string()));
            }
            search_from = end;
        }
    }

    let mut ti = 0;
    while ti < bytes.len() {
        if bytes[ti].is_ascii_digit() && (ti == 0 || !bytes[ti - 1].is_ascii_alphanumeric()) {
            let start = ti;
            let mut p = ti;
            while p < bytes.len() && bytes[p].is_ascii_digit() {
                p += 1;
            }
            let hour_str = &text[start..p];
            let mut min_val = 0i8;
            let mut has_colon = false;
            if p < bytes.len() && bytes[p] == b':' {
                let mstart = p + 1;
                if mstart + 2 <= bytes.len()
                    && bytes[mstart].is_ascii_digit()
                    && bytes[mstart + 1].is_ascii_digit()
                    && let Ok(m) = text[mstart..mstart + 2].parse::<i8>()
                {
                    min_val = m;
                    p = mstart + 2;
                    has_colon = true;
                }
            }
            let mut ampm_p = p;
            while ampm_p < bytes.len() && bytes[ampm_p] == b' ' {
                ampm_p += 1;
            }
            let mut ampm = None;
            if let Some(tag) = text.get(ampm_p..ampm_p.saturating_add(2)) {
                let tag = tag.to_ascii_lowercase();
                if (tag == "am" || tag == "pm")
                    && (ampm_p + 2 == bytes.len() || !bytes[ampm_p + 2].is_ascii_alphanumeric())
                {
                    ampm = Some(tag);
                    p = ampm_p + 2;
                }
            }
            let before_num = text[..start].trim_end();
            let after_dot = bytes.get(p) == Some(&b'.');
            let preceded_by_at = before_num.ends_with('@')
                || (before_num.len() >= 2
                    && before_num.as_bytes()[before_num.len() - 2..].eq_ignore_ascii_case(b"at")
                    && (before_num.len() == 2
                        || !before_num.as_bytes()[before_num.len() - 3].is_ascii_alphanumeric()));
            let bare_at_hour = if !has_colon && ampm.is_none() && !after_dot && preceded_by_at {
                let mut ws = p;
                while ws < bytes.len() && bytes[ws] == b' ' {
                    ws += 1;
                }
                let mut wend = ws;
                while wend < bytes.len()
                    && (bytes[wend].is_ascii_alphabetic() || bytes[wend] == b'%')
                {
                    wend += 1;
                }
                let next_tok = text[ws..wend].to_ascii_lowercase();
                let blocked_next = matches!(
                    next_tok.as_str(),
                    "%" | "percent"
                        | "min"
                        | "mins"
                        | "minute"
                        | "minutes"
                        | "sec"
                        | "secs"
                        | "second"
                        | "seconds"
                        | "hr"
                        | "hrs"
                        | "hour"
                        | "hours"
                        | "day"
                        | "days"
                        | "week"
                        | "weeks"
                        | "month"
                        | "months"
                        | "year"
                        | "years"
                        | "km"
                        | "mi"
                        | "mile"
                        | "miles"
                        | "m"
                        | "meter"
                        | "meters"
                        | "kg"
                        | "lb"
                        | "lbs"
                        | "items"
                        | "photos"
                        | "tasks"
                        | "notes"
                        | "events"
                        | "people"
                        | "dollars"
                        | "rupees"
                        | "euros"
                        | "pounds"
                        | "degrees"
                );
                !blocked_next && !text[ws..].starts_with(['$', '€', '£'])
            } else {
                false
            };
            if (has_colon || ampm.is_some() || bare_at_hour)
                && let Ok(mut hour) = hour_str.parse::<i8>()
            {
                if let Some(tag) = ampm {
                    if tag == "pm" && hour < 12 {
                        hour += 12;
                    } else if tag == "am" && hour == 12 {
                        hour = 0;
                    }
                } else if bare_at_hour {
                    if !(1..=23).contains(&hour) {
                        ti = p.max(ti + 1);
                        continue;
                    }
                    if (1..=6).contains(&hour) {
                        hour += 12;
                    }
                }
                if (0..=23).contains(&hour)
                    && (0..=59).contains(&min_val)
                    && !overlaps(start, p, consumed)
                    && !found.iter().any(|(s, e, _, _)| start < *e && p > *s)
                {
                    found.push((
                        start,
                        p,
                        text[start..p].to_owned(),
                        format!("{ref_date}T{hour:02}:{min_val:02}"),
                    ));
                    bare_time_starts.push(start);
                    ti = p;
                    continue;
                }
            }
            ti = p.max(ti + 1);
        } else {
            ti += 1;
        }
    }

    for (word, hour) in [("midnight", 0i8), ("midday", 12i8), ("noon", 12i8)] {
        let mut pos = 0;
        while let Some(hit) = lower[pos..].find(word) {
            let start = pos + hit;
            let end = start + word.len();
            let left_ok = start == 0 || !bytes[start - 1].is_ascii_alphanumeric();
            let right_ok = end == bytes.len() || !bytes[end].is_ascii_alphanumeric();
            if left_ok
                && right_ok
                && !overlaps(start, end, consumed)
                && !found.iter().any(|(s, e, _, _)| start < *e && end > *s)
            {
                found.push((
                    start,
                    end,
                    text[start..end].to_owned(),
                    format!("{ref_date}T{hour:02}:00"),
                ));
                bare_time_starts.push(start);
            }
            pos = end;
        }
    }

    found.sort_by_key(|(s, _, _, _)| *s);

    let mut merged: Vec<(usize, usize, String, String)> = Vec::with_capacity(found.len());
    for mut item in found {
        let is_bare_time = bare_time_starts.contains(&item.0);
        if is_bare_time
            && let Some(prev) = merged.last_mut()
            && item.3.len() == 16
            && item.3.as_bytes().get(10) == Some(&b'T')
            && prev.1 <= item.0
        {
            let between_raw = lower[prev.1..item.0].trim();
            let between_after_comma = between_raw.trim_start_matches(',').trim();
            if prev.3.len() == 10
                && (matches!(
                    between_raw,
                    "" | "at" | "@" | "from" | "between" | "around" | ","
                ) || matches!(between_after_comma, "at" | "from" | "between" | "around"))
            {
                prev.1 = item.1;
                prev.2 = text[prev.0..item.1].to_owned();
                prev.3 = format!("{}{}", prev.3, &item.3[10..]);
                continue;
            }
            if prev.3.len() == 16
                && prev.3.as_bytes().get(10) == Some(&b'T')
                && (matches!(
                    between_raw,
                    "to" | "-"
                        | "–"
                        | "—"
                        | "until"
                        | "til"
                        | "till"
                        | "through"
                        | "thru"
                        | "and"
                        | ","
                ) || matches!(
                    between_after_comma,
                    "to" | "until" | "til" | "till" | "through" | "thru" | "and"
                ))
            {
                item.3 = format!("{}{}", &prev.3[..10], &item.3[10..]);
            }
        }
        if item.3.len() == 10
            && let Some(prev) = merged.last_mut()
            && bare_time_starts.contains(&prev.0)
            && prev.3.len() == 16
            && prev.3.as_bytes().get(10) == Some(&b'T')
            && prev.1 <= item.0
        {
            let between_raw = lower[prev.1..item.0].trim();
            let between_after_comma = between_raw.trim_start_matches(',').trim();
            if matches!(between_raw, "" | "on" | "for" | ",")
                || matches!(between_after_comma, "on" | "for")
            {
                bare_time_starts.retain(|&s| s != prev.0);
                let prev_start = prev.0;
                prev.1 = item.1;
                prev.2 = text[prev.0..item.1].to_owned();
                prev.3 = format!("{}{}", item.3, &prev.3[10..]);
                if merged.len() >= 2 {
                    let paired_idx = merged.len() - 2;
                    if bare_time_starts.contains(&merged[paired_idx].0)
                        && merged[paired_idx].3.len() == 16
                        && merged[paired_idx].3.as_bytes().get(10) == Some(&b'T')
                        && merged[paired_idx].1 <= prev_start
                        && matches!(
                            lower[merged[paired_idx].1..prev_start].trim(),
                            "to" | "-" | "–" | "—" | "until" | "til" | "till" | "through" | "thru"
                        )
                    {
                        bare_time_starts.retain(|&s| s != merged[paired_idx].0);
                        merged[paired_idx].3 = format!("{}{}", item.3, &merged[paired_idx].3[10..]);
                    }
                }
                continue;
            }
        }
        merged.push(item);
    }

    // Attach trailing part-of-day ("Sunday evening", "tomorrow morning") to date-only items
    // as a time window unless an anchored event time matches that part of day.
    for item in &mut merged {
        if item.3.len() != 10 {
            continue;
        }
        let after = lower[item.1..].trim_start();
        let ws_len = lower[item.1..].len() - after.len();
        let next_word = after
            .split(|c: char| !c.is_ascii_alphabetic())
            .next()
            .unwrap_or("");
        let window_spec = match next_word {
            "morning" => Some(("06:00", "12:00", 5..=11)),
            "afternoon" => Some(("12:00", "17:00", 12..=16)),
            "evening" => Some(("17:00", "21:00", 17..=21)),
            "night" => Some(("20:00", "23:59", 19..=23)),
            _ => None,
        };
        if let Some((start_hm, end_hm, hour_range)) = window_spec {
            let end = item.1 + ws_len + next_word.len();
            if !overlaps(item.1, end, consumed) {
                item.1 = end;
                item.2 = text[item.0..end].to_owned();
                item.3 = if let Some(dt) = event_dt.filter(|dt| hour_range.contains(&dt.hour())) {
                    format!("{}T{:02}:{:02}", item.3, dt.hour(), dt.minute())
                } else {
                    let day = item.3.clone();
                    format!("{day}T{start_hm}..{day}T{end_hm}")
                };
            }
        }
    }
    merged
}

fn parse_small_count(word: &str) -> Option<i64> {
    if let Ok(n) = word.parse::<i64>() {
        return (1..=366).contains(&n).then_some(n);
    }
    match word {
        "a" | "an" | "one" => Some(1),
        "two" => Some(2),
        "three" => Some(3),
        "four" => Some(4),
        "five" => Some(5),
        "six" => Some(6),
        "seven" => Some(7),
        "eight" => Some(8),
        "nine" => Some(9),
        "ten" => Some(10),
        "eleven" => Some(11),
        "twelve" => Some(12),
        _ => None,
    }
}

fn preceded_by_naming_keyword(lower_prefix: &str) -> bool {
    let trimmed = lower_prefix.trim_end_matches(|c: char| {
        c.is_whitespace() || matches!(c, '"' | '\'' | '“' | '‘' | '(' | '[')
    });
    ["named", "called", "titled"].iter().any(|kw| {
        trimmed.ends_with(kw) && {
            let idx = trimmed.len() - kw.len();
            idx == 0 || !trimmed.as_bytes()[idx - 1].is_ascii_alphanumeric()
        }
    })
}

fn shift_month_iso(date: Date, delta: i32) -> String {
    let total = i32::from(date.year()) * 12 + (i32::from(date.month()) - 1) + delta;
    let year = total.div_euclid(12);
    let month = total.rem_euclid(12) + 1;
    format!("{year:04}-{month:02}")
}

fn find_named_months(
    text: &str,
    lower: &str,
    today: Date,
    consumed: &[(usize, usize)],
    found: &mut Vec<(usize, usize, String, String)>,
) {
    let bytes = lower.as_bytes();
    let mut tokens: Vec<(usize, usize)> = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_alphanumeric() {
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_alphanumeric() {
                i += 1;
            }
            tokens.push((start, i));
        } else {
            i += 1;
        }
    }

    let mut skip_until = 0usize;
    let mut idx = 0usize;
    while idx < tokens.len() {
        if idx < skip_until {
            idx += 1;
            continue;
        }
        let (m_start, m_end) = tokens[idx];
        let Some((month, unambiguous_bare)) = month_number(&lower[m_start..m_end]) else {
            idx += 1;
            continue;
        };

        // Pattern A: Day Month [Year], e.g. "19 December", "3 November 2026", "19th of Dec".
        if idx > skip_until
            && let Some(prev) = tokens.get(idx - 1)
            && (prev.0 == 0 || bytes.get(prev.0 - 1) != Some(&b':'))
            && day_month_gap_ok(&lower[prev.1..m_start])
            && let Some(day) = parse_day_token(&lower[prev.0..prev.1])
            && !preceded_by_naming_keyword(&lower[..prev.0])
        {
            let mut end = m_end;
            let mut end_idx = idx;
            let mut year = today.year();
            if let Some(next) = tokens.get(idx + 1)
                && year_gap_ok(&lower[m_end..next.0])
                && let Some(y) = parse_year_token(&lower[next.0..next.1])
            {
                year = y;
                end = next.1;
                end_idx = idx + 1;
            }
            if let Ok(d) = Date::new(year, month, day)
                && !overlaps(prev.0, end, consumed)
                && !found.iter().any(|(s, e, _, _)| prev.0 < *e && end > *s)
            {
                found.push((prev.0, end, text[prev.0..end].to_owned(), d.to_string()));
                skip_until = end_idx + 1;
                idx = skip_until;
                continue;
            }
        }

        // Pattern B: Month Day [Year], e.g. "December 19", "Dec 19, 2026", "May 5".
        if let Some(next) = tokens.get(idx + 1)
            && month_day_gap_ok(&lower[m_end..next.0])
            && let Some(day) = parse_day_token(&lower[next.0..next.1])
            && !matches!(bytes.get(next.1), Some(b':'))
            && !tokens
                .get(idx + 2)
                .filter(|t| lower[next.1..t.0].trim().is_empty())
                .is_some_and(|t| matches!(&lower[t.0..t.1], "am" | "pm"))
            && !preceded_by_naming_keyword(&lower[..m_start])
        {
            let mut end = next.1;
            let mut end_idx = idx + 1;
            let mut year = today.year();
            if let Some(after_day) = tokens.get(idx + 2)
                && year_gap_ok(&lower[next.1..after_day.0])
                && let Some(y) = parse_year_token(&lower[after_day.0..after_day.1])
            {
                year = y;
                end = after_day.1;
                end_idx = idx + 2;
            }
            if let Ok(d) = Date::new(year, month, day)
                && !overlaps(m_start, end, consumed)
                && !found.iter().any(|(s, e, _, _)| m_start < *e && end > *s)
            {
                found.push((m_start, end, text[m_start..end].to_owned(), d.to_string()));
                skip_until = end_idx + 1;
                idx = skip_until;
                continue;
            }
        }

        // Pattern C: [last|this|next] Month [Year], e.g. "in November", "November 2026".
        let modifier = if idx > skip_until
            && let Some(prev) = tokens.get(idx - 1)
            && lower[prev.1..m_start].trim().is_empty()
            && matches!(&lower[prev.0..prev.1], "last" | "this" | "next")
        {
            Some((prev.0, &lower[prev.0..prev.1]))
        } else {
            None
        };
        let start = modifier.map_or(m_start, |(s, _)| s);
        let has_temporal_prep = idx > 0
            && modifier.is_none()
            && lower[tokens[idx - 1].1..m_start].trim().is_empty()
            && matches!(
                &lower[tokens[idx - 1].0..tokens[idx - 1].1],
                "in" | "during"
                    | "for"
                    | "from"
                    | "since"
                    | "before"
                    | "after"
                    | "until"
                    | "til"
                    | "till"
                    | "through"
                    | "of"
            );
        let explicit_year = tokens
            .get(idx + 1)
            .filter(|next| year_gap_ok(&lower[m_end..next.0]))
            .and_then(|next| parse_year_token(&lower[next.0..next.1]).map(|y| (next.1, y)));

        let ambiguous_bare = !unambiguous_bare
            && modifier.is_none()
            && explicit_year.is_none()
            && !has_temporal_prep;
        if !ambiguous_bare && !preceded_by_naming_keyword(&lower[..start]) {
            let year = match (explicit_year, modifier.map(|(_, m)| m)) {
                (Some((_, y)), _) => y,
                (None, Some("last")) => {
                    if month < today.month() {
                        today.year()
                    } else {
                        today.year() - 1
                    }
                }
                (None, Some("next")) => {
                    if month > today.month() {
                        today.year()
                    } else {
                        today.year() + 1
                    }
                }
                _ => today.year(),
            };
            let (end, end_idx) = explicit_year.map_or((m_end, idx), |(e, _)| (e, idx + 1));
            if !overlaps(start, end, consumed)
                && !found.iter().any(|(s, e, _, _)| start < *e && end > *s)
            {
                found.push((
                    start,
                    end,
                    text[start..end].to_owned(),
                    format!("{year:04}-{month:02}"),
                ));
                skip_until = end_idx + 1;
                idx = skip_until;
                continue;
            }
        }

        idx += 1;
    }
}

fn month_number(tok: &str) -> Option<(i8, bool)> {
    match tok {
        "january" => Some((1, true)),
        "jan" => Some((1, false)),
        "february" => Some((2, true)),
        "feb" => Some((2, false)),
        "march" | "mar" => Some((3, false)),
        "april" => Some((4, true)),
        "apr" => Some((4, false)),
        "may" => Some((5, false)),
        "june" => Some((6, true)),
        "jun" => Some((6, false)),
        "july" => Some((7, true)),
        "jul" => Some((7, false)),
        "august" => Some((8, true)),
        "aug" => Some((8, false)),
        "september" => Some((9, true)),
        "sep" | "sept" => Some((9, false)),
        "october" => Some((10, true)),
        "oct" => Some((10, false)),
        "november" => Some((11, true)),
        "nov" => Some((11, false)),
        "december" => Some((12, true)),
        "dec" => Some((12, false)),
        _ => None,
    }
}

fn parse_day_token(tok: &str) -> Option<i8> {
    let core = tok
        .strip_suffix("st")
        .or_else(|| tok.strip_suffix("nd"))
        .or_else(|| tok.strip_suffix("rd"))
        .or_else(|| tok.strip_suffix("th"))
        .unwrap_or(tok);
    if core.is_empty() || core.len() > 2 || !core.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let day = core.parse::<i8>().ok()?;
    (1..=31).contains(&day).then_some(day)
}

fn parse_year_token(tok: &str) -> Option<i16> {
    if tok.len() != 4 || !tok.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let year = tok.parse::<i16>().ok()?;
    (1900..=2100).contains(&year).then_some(year)
}

fn day_month_gap_ok(gap: &str) -> bool {
    let trimmed = gap.trim();
    trimmed.is_empty() || trimmed == "of"
}

fn month_day_gap_ok(gap: &str) -> bool {
    let trimmed = gap.trim();
    trimmed.is_empty() || trimmed == "."
}

fn year_gap_ok(gap: &str) -> bool {
    let trimmed = gap.trim();
    trimmed.is_empty() || trimmed == "," || trimmed == "." || trimmed == ".,"
}

fn find_phones(text: &str, consumed: &[(usize, usize)]) -> Vec<(usize, usize, String, String)> {
    let mut found = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if (bytes[i] == b'+' || bytes[i] == b'(' || bytes[i].is_ascii_digit())
            && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric())
        {
            let start = i;
            let mut end = i;
            let mut digits = 0usize;
            let mut has_sep = false;
            while end < bytes.len() {
                let b = bytes[end];
                if b.is_ascii_digit() {
                    digits += 1;
                    end += 1;
                } else if matches!(b, b'-' | b' ' | b'(' | b')' | b'.')
                    || (b == b'+' && end == start)
                {
                    if b != b'+' {
                        has_sep = true;
                    }
                    end += 1;
                } else {
                    break;
                }
            }
            while end > start && !bytes[end - 1].is_ascii_digit() {
                end -= 1;
            }
            let raw = &text[start..end];
            if (7..=15).contains(&digits)
                && (has_sep || raw.starts_with('+'))
                && !overlaps(start, end, consumed)
            {
                let mut norm = String::new();
                if raw.starts_with('+') {
                    norm.push('+');
                }
                for c in raw.chars() {
                    if c.is_ascii_digit() {
                        norm.push(c);
                    }
                }
                found.push((start, end, raw.to_owned(), norm));
                i = end;
                continue;
            }
            i = end.max(i + 1);
        } else {
            i += 1;
        }
    }
    found
}

fn find_numbers(text: &str, consumed: &[(usize, usize)]) -> Vec<(usize, usize, String, String)> {
    let mut found = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric()) {
            let start = i;
            let mut end = i;
            while end < bytes.len()
                && (bytes[end].is_ascii_digit() || bytes[end] == b'.' || bytes[end] == b',')
            {
                end += 1;
            }
            while end > start && matches!(bytes[end - 1], b'.' | b',') {
                end -= 1;
            }
            if !overlaps(start, end, consumed) {
                let num_clean = text[start..end].replace(',', "");
                if num_clean.parse::<f64>().is_ok() {
                    let mut full_end = end;
                    let mut unit = String::new();
                    let mut ws = end;
                    while ws < bytes.len() && bytes[ws] == b' ' {
                        ws += 1;
                    }
                    let mut wend = ws;
                    while wend < bytes.len()
                        && (bytes[wend].is_ascii_alphabetic() || bytes[wend] == b'%')
                    {
                        wend += 1;
                    }
                    if wend > ws {
                        let cand = text[ws..wend].to_ascii_lowercase();
                        if matches!(
                            cand.as_str(),
                            "km" | "mi"
                                | "miles"
                                | "mile"
                                | "m"
                                | "meter"
                                | "meters"
                                | "metre"
                                | "metres"
                                | "min"
                                | "mins"
                                | "minute"
                                | "minutes"
                                | "sec"
                                | "secs"
                                | "second"
                                | "seconds"
                                | "hr"
                                | "hrs"
                                | "hour"
                                | "hours"
                                | "kg"
                                | "lb"
                                | "lbs"
                                | "days"
                                | "day"
                                | "ml"
                                | "oz"
                                | "%"
                        ) {
                            unit = cand;
                            full_end = wend;
                        }
                    }
                    let norm = if unit.is_empty() {
                        num_clean
                    } else {
                        format!("{num_clean} {unit}")
                    };
                    found.push((start, full_end, text[start..full_end].to_owned(), norm));
                    i = full_end;
                    continue;
                }
            }
            i = end.max(i + 1);
        } else {
            i += 1;
        }
    }
    let lower = text.to_ascii_lowercase();
    for (phrase, norm) in [
        ("half an hour", "30 min"),
        ("a half hour", "30 min"),
        ("half hour", "30 min"),
        ("an hour", "60 min"),
        ("one hour", "60 min"),
        ("two hours", "120 min"),
        ("three hours", "180 min"),
        ("a minute", "1 min"),
        ("one minute", "1 min"),
        ("fifteen minutes", "15 min"),
        ("thirty minutes", "30 min"),
        ("forty five minutes", "45 min"),
        ("forty-five minutes", "45 min"),
    ] {
        let mut pos = 0;
        while let Some(hit) = lower[pos..].find(phrase) {
            let start = pos + hit;
            let end = start + phrase.len();
            let left_ok = start == 0 || !bytes[start - 1].is_ascii_alphanumeric();
            let right_ok = end == bytes.len() || !bytes[end].is_ascii_alphanumeric();
            let next_word = lower[end..]
                .split_whitespace()
                .next()
                .unwrap_or("")
                .trim_end_matches(|c: char| !c.is_ascii_alphabetic());
            let time_offset_suffix = matches!(next_word, "ago" | "later" | "earlier" | "before");
            if left_ok
                && right_ok
                && !time_offset_suffix
                && !overlaps(start, end, consumed)
                && !found.iter().any(|(s, e, _, _)| start < *e && end > *s)
            {
                found.push((start, end, text[start..end].to_owned(), norm.to_owned()));
            }
            pos = end;
        }
    }
    found.sort_by_key(|(s, _, _, _)| *s);
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_and_time_range_propagates_preceding_date_to_end_time() {
        let state = SessionState::default();
        let vals = extract_values(
            "Schedule coffee with Ana on Friday from 3 pm to 4 pm",
            &[],
            &state,
            "Asia/Kolkata",
            Some("2026-12-11T10:00:00"),
            None,
        );
        let dates: Vec<&str> = vals
            .iter()
            .filter(|v| v.kind == ValueKind::Date)
            .map(|v| v.normalized.as_str())
            .collect();
        assert_eq!(dates, vec!["2026-12-18T15:00", "2026-12-18T16:00"]);
    }

    #[test]
    fn date_range_connector_does_not_overwrite_explicit_date_on_second_time() {
        let state = SessionState::default();
        let vals = extract_values(
            "Move it from Friday at 3 pm to 2026-12-20T16:00",
            &[],
            &state,
            "Asia/Kolkata",
            Some("2026-12-11T10:00:00"),
            None,
        );
        let dates: Vec<&str> = vals
            .iter()
            .filter(|v| v.kind == ValueKind::Date)
            .map(|v| v.normalized.as_str())
            .collect();
        assert_eq!(dates, vec!["2026-12-18T15:00", "2026-12-20T16:00"]);
    }

    #[test]
    fn last_n_days_and_nights_extract_inclusive_range() {
        let state = SessionState::default();
        let vals = extract_values(
            "How did I sleep over the last 7 nights?",
            &[],
            &state,
            "Asia/Kolkata",
            Some("2026-12-15T10:00:00"),
            None,
        );
        let dates: Vec<&str> = vals
            .iter()
            .filter(|v| v.kind == ValueKind::Date)
            .map(|v| v.normalized.as_str())
            .collect();
        assert_eq!(dates, vec!["2026-12-09..2026-12-15"]);
        assert!(
            vals.iter().all(|v| v.kind != ValueKind::Number),
            "expected last 7 nights not to emit a standalone number handle: {vals:?}"
        );
    }

    #[test]
    fn named_months_years_days_and_noon_extract_cleanly_without_false_positives() {
        let state = SessionState::default();
        let now = Some("2026-12-15T10:00:00");
        let dates_of = |ask: &str| -> Vec<String> {
            extract_values(ask, &[], &state, "Asia/Kolkata", now, None)
                .into_iter()
                .filter(|v| v.kind == ValueKind::Date)
                .map(|v| v.normalized)
                .collect()
        };

        assert_eq!(
            dates_of("Show photos from Goa in November"),
            vec!["2026-11"]
        );
        let nov_2026 = extract_values(
            "Show photos from Goa in November 2026",
            &[],
            &state,
            "Asia/Kolkata",
            now,
            None,
        );
        assert_eq!(
            nov_2026
                .iter()
                .map(|v| v.normalized.as_str())
                .collect::<Vec<_>>(),
            vec!["2026-11"]
        );
        assert_eq!(
            dates_of("Show photos from Goa in December"),
            vec!["2026-12"]
        );
        assert_eq!(
            dates_of("Am I free today at noon?"),
            vec!["2026-12-15T12:00"]
        );
        assert!(dates_of("May I ask a question?").is_empty());
        assert_eq!(dates_of("trips in May"), vec!["2026-05"]);
        assert_eq!(
            dates_of("Priya's birthday is 19 December"),
            vec!["2026-12-19"]
        );
        assert_eq!(dates_of("from last November"), vec!["2026-11"]);
        assert_eq!(dates_of("until next January"), vec!["2027-01"]);
    }

    #[test]
    fn temporal_extractors_cover_hindi_ago_go_back_same_month_and_part_of_day() {
        let state = SessionState {
            date_focus: Some("2026-11".to_owned()),
            ..SessionState::default()
        };
        let now = Some("2026-12-16T10:00:00");
        let dates_of = |ask: &str, st: &SessionState, ev: Option<&str>| -> Vec<String> {
            extract_values(ask, &[], st, "Asia/Kolkata", now, ev)
                .into_iter()
                .filter(|v| v.kind == ValueKind::Date)
                .map(|v| v.normalized)
                .collect()
        };

        assert_eq!(
            dates_of("three days ago instead", &state, None),
            vec!["2026-12-13"]
        );
        assert_eq!(
            dates_of("what about fuel that same month?", &state, None),
            vec!["2026-11"]
        );
        assert_eq!(
            dates_of(
                "move reminder to Sunday evening",
                &state,
                Some("2026-12-19T18:30")
            ),
            vec!["2026-12-20T18:30"]
        );
        let day_state = SessionState {
            date_focus: Some("2026-12-15".to_owned()),
            ..SessionState::default()
        };
        assert_eq!(
            dates_of("go back 2 days", &day_state, None),
            vec!["2026-12-13"]
        );
    }

    #[test]
    fn english_relative_dates_and_bare_ordinals_extract_cleanly() {
        let state = SessionState::default();
        let now = Some("2026-12-16T10:00:00");
        let dates_of = |ask: &str| -> Vec<String> {
            extract_values(ask, &[], &state, "Asia/Kolkata", now, None)
                .into_iter()
                .filter(|v| v.kind == ValueKind::Date)
                .map(|v| v.normalized)
                .collect()
        };

        assert_eq!(dates_of("what is tomorrow?"), vec!["2026-12-17"]);
        assert_eq!(dates_of("anything tmr?"), vec!["2026-12-17"]);
        assert_eq!(dates_of("what about today?"), vec!["2026-12-16"]);
        assert_eq!(
            dates_of("remind me to pay rent on the 1st"),
            vec!["2027-01-01"]
        );
        assert_eq!(dates_of("submit invoice by the 20th"), vec!["2026-12-20"]);
        assert!(dates_of("meet on the 1st floor").is_empty());

        let m1_vals = extract_values(
            "put coffee with leo on saturday at 10 for an hour",
            &[],
            &state,
            "Asia/Kolkata",
            now,
            None,
        );
        let m1_dates: Vec<&str> = m1_vals
            .iter()
            .filter(|v| v.kind == ValueKind::Date)
            .map(|v| v.normalized.as_str())
            .collect();
        let m1_nums: Vec<&str> = m1_vals
            .iter()
            .filter(|v| v.kind == ValueKind::Number)
            .map(|v| v.normalized.as_str())
            .collect();
        assert_eq!(m1_dates, vec!["2026-12-19T10:00"]);
        assert_eq!(m1_nums, vec!["60 min"]);

        assert_eq!(
            dates_of("schedule lunch tomorrow at 2"),
            vec!["2026-12-17T14:00"]
        );
        assert_eq!(
            dates_of("how much did i sleep last night"),
            vec!["2026-12-15T20:00"]
        );
        assert!(dates_of("looking at 10 photos").is_empty());
        assert!(dates_of("I spent ₹10").is_empty());
    }

    #[test]
    fn round4_composition_merges_time_then_day_windows_weekends_and_next_weekday() {
        let state = SessionState::default();
        // Thursday 2026-12-17
        let now = Some("2026-12-17T09:00:00");
        let dates_of = |ask: &str| -> Vec<String> {
            extract_values(ask, &[], &state, "Asia/Kolkata", now, None)
                .into_iter()
                .filter(|v| v.kind == ValueKind::Date)
                .map(|v| v.normalized)
                .collect()
        };

        assert_eq!(
            dates_of("is 3pm tomorrow open on my calendar"),
            vec!["2026-12-18T15:00"]
        );
        assert_eq!(
            dates_of("move yoga to 8am on saturday"),
            vec!["2026-12-19T08:00"]
        );
        assert_eq!(
            dates_of("am i busy saturday morning"),
            vec!["2026-12-19T06:00..2026-12-19T12:00"]
        );
        assert_eq!(
            dates_of("what's due this weekend"),
            vec!["2026-12-19..2026-12-20"]
        );
        assert_eq!(
            dates_of("next weekend plans"),
            vec!["2026-12-26..2026-12-27"]
        );
        assert_eq!(
            dates_of("which weekday did i walk the most steps over the past week"),
            vec!["2026-12-11..2026-12-17"]
        );
        assert_eq!(
            dates_of("set up lunch with priya next friday at 1pm"),
            vec!["2026-12-25T13:00"]
        );
        assert_eq!(
            dates_of("set up lunch with priya this friday at 1pm"),
            vec!["2026-12-18T13:00"]
        );
        assert_eq!(
            dates_of("shift the dentist call reminder to next wednesday"),
            vec!["2026-12-23"]
        );
    }
}
