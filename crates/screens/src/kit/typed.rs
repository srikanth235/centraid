//! A NUMBER AS A MEMBER TYPES IT. A comma before three digits groups thousands ("1,250"); any other
//! last mark is the decimal one ("72,5" and "72.5").

fn digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

fn grouped(text: &str, mark: char) -> bool {
    let parts: Vec<&str> = text.split(mark).collect();
    let Some((last, head)) = parts.split_last() else {
        return false;
    };
    !head.is_empty()
        && last.len() == 3
        && (1..=3).contains(&head[0].len())
        && !head[0].starts_with('0')
        && head[1..].iter().all(|part| matches!(part.len(), 2 | 3))
        && parts.iter().all(|part| digits(part))
}

/// The typed number with a point for its decimals and no grouping, or `None` when it is not one.
#[must_use]
pub fn plain(text: &str) -> Option<String> {
    let text = text.trim();
    let (sign, text) = match text.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", text.strip_prefix('+').unwrap_or(text)),
    };
    let decimal = match (text.rfind('.'), text.rfind(',')) {
        (Some(dot), Some(comma)) => Some(dot.max(comma)),
        (None, Some(_)) if grouped(text, ',') => None,
        (Some(_), None) if text.matches('.').count() > 1 && grouped(text, '.') => None,
        (dot, comma) => dot.or(comma),
    };
    let (whole, fraction) = decimal.map_or((text, ""), |at| (&text[..at], &text[at + 1..]));
    let whole = match whole.find([',', '.']) {
        Some(at) => {
            let mark = whole[at..].chars().next()?;
            if text[whole.len()..].starts_with(mark) || !grouped(whole, mark) {
                return None;
            }
            whole.replace(mark, "")
        }
        None => whole.to_owned(),
    };
    if (whole.is_empty() || decimal.is_some()) && fraction.is_empty()
        || !whole
            .bytes()
            .chain(fraction.bytes())
            .all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    let whole = if whole.is_empty() { "0" } else { &whole };
    Some(if fraction.is_empty() {
        format!("{sign}{whole}")
    } else {
        format!("{sign}{whole}.{fraction}")
    })
}

#[must_use]
pub fn number(text: &str) -> Option<f64> {
    plain(text)?
        .parse()
        .ok()
        .filter(|value: &f64| value.is_finite())
}

#[must_use]
pub fn whole(text: &str) -> Option<i64> {
    let plain = plain(text)?;
    match plain.split_once('.') {
        Some((whole, fraction)) if fraction.bytes().all(|byte| byte == b'0') => whole.parse().ok(),
        Some(_) => None,
        None => plain.parse().ok(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_comma_is_the_decimal_mark_unless_it_groups_thousands() {
        for (typed, meant) in [
            ("72,5", Some("72.5")),
            ("72.5", Some("72.5")),
            ("1,250", Some("1250")),
            ("1,250.5", Some("1250.5")),
            ("1.250,5", Some("1250.5")),
            ("1.250.000", Some("1250000")),
            ("12,50,000", Some("1250000")),
            ("0,125", Some("0.125")),
            ("1.250", Some("1.250")),
            ("-1,5", Some("-1.5")),
            (",5", Some("0.5")),
            ("72,", None),
            ("1,2,3", None),
            ("1,234,56", None),
            ("1,25.5", None),
            ("- 5", None),
            ("7a", None),
            ("", None),
            ("-", None),
            (",", None),
        ] {
            assert_eq!(plain(typed).as_deref(), meant, "{typed}");
        }
        assert_eq!(whole("1,250"), Some(1_250));
        assert_eq!(whole("2.0"), Some(2));
        assert_eq!(whole("2,5"), None);
        assert_eq!(number("72,5"), Some(72.5));
        assert_eq!(number(&"9".repeat(400)), None);
    }
}
