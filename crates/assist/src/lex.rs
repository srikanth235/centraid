use std::collections::BTreeSet;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LexedTurn {
    pub numbers: Vec<String>,
    pub money: Vec<String>,
    pub phones: Vec<String>,
    pub emails: Vec<String>,
}

impl LexedTurn {
    #[must_use]
    pub fn extract(user_text: &str, ocr_lines: &[String], prev_stmt: Option<&str>) -> Self {
        let mut nums = BTreeSet::new();
        let mut money = BTreeSet::new();
        let mut phones = BTreeSet::new();
        let mut emails = BTreeSet::new();

        for text in std::iter::once(user_text)
            .chain(ocr_lines.iter().map(String::as_str))
            .chain(prev_stmt.into_iter())
        {
            extract_from_text(text, &mut nums, &mut money, &mut phones, &mut emails);
        }

        Self {
            numbers: nums.into_iter().collect(),
            money: money.into_iter().collect(),
            phones: phones.into_iter().collect(),
            emails: emails.into_iter().collect(),
        }
    }

    #[must_use]
    pub fn contains_number(&self, num: &str) -> bool {
        let clean = num.trim().replace(',', "");
        self.numbers.iter().any(|n| n == &clean)
    }
}

#[must_use]
pub fn prior_money(reply: &str) -> Vec<String> {
    LexedTurn::extract("", &[], Some(reply)).money
}

fn extract_from_text(
    text: &str,
    nums: &mut BTreeSet<String>,
    money: &mut BTreeSet<String>,
    phones: &mut BTreeSet<String>,
    emails: &mut BTreeSet<String>,
) {
    let tokens: Vec<&str> = text.split_whitespace().collect();
    let mut prev_num: Option<String> = None;
    for raw_tok in tokens {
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
        if ((tok.starts_with('+') || tok.contains('-')) && (7..=15).contains(&digits_only.len()))
            || (digits_only.len() >= 10 && tok.bytes().all(|b| b.is_ascii_digit()))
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
            let raw = text[start..i].trim_end_matches(['.', ',']);
            let clean = raw.replace(',', "");
            if is_plain_number(&clean) {
                nums.insert(clean);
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
    }
}
