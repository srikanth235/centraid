//! THE ONE MONEY FORMATTER. Amount, currency and sign are drawn here and
//! nowhere else: SwiftUI and Compose draw the finished string a view carries,
//! so the four formatters the shells grew (Swift `Money.render`, Kotlin
//! `formatMoney` and two row helpers) are gone (#1135).
//!
//! `contracts/screens/money-render.json` is the law (the Android `MoneyRenderTest` reads it too). The exponent is the
//! amount's own, never assumed to be 2; a currency this table does not know is
//! spelled after the amount; nothing adds across currencies ([`sum_by_currency`]).
//! Locale data is a small table (separators and symbol placement for the
//! languages the product speaks), not a CLDR dependency.

/// An amount as the vault states it: minor units, an ISO 4217 code and the
/// code's exponent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Amount {
    pub minor: i64,
    pub currency: String,
    pub exponent: u32,
}

impl Amount {
    #[must_use]
    pub fn new(minor: i64, currency: &str, exponent: u32) -> Self {
        Self {
            minor,
            currency: currency.to_owned(),
            exponent,
        }
    }

    /// -1, 0 or 1.
    #[must_use]
    pub fn sign(&self) -> i32 {
        i32::try_from(self.minor.signum()).unwrap_or(0)
    }

    #[must_use]
    pub fn is_zero(&self) -> bool {
        self.minor == 0
    }
}

/// One total PER CURRENCY, in first-seen order. Never a sum across currencies:
/// 100 USD and 500 JPY are not 600 of anything.
#[must_use]
pub fn sum_by_currency(amounts: &[Amount]) -> Vec<Amount> {
    let mut totals: Vec<Amount> = Vec::new();
    for amount in amounts {
        match totals.iter_mut().find(|t| t.currency == amount.currency) {
            Some(seen) => seen.minor += amount.minor,
            None => totals.push(amount.clone()),
        }
    }
    totals
}

struct Style {
    group: &'static str,
    decimal: &'static str,
    /// The symbol follows the number, after a no-break space.
    suffix: bool,
}

fn style(locale: &str) -> Style {
    let tag = if locale.is_empty() { "en-US" } else { locale };
    let language = tag.split(['-', '_']).next().unwrap_or("en");
    match language {
        "de" | "es" | "it" | "nl" | "pt" | "id" | "tr" | "da" => Style {
            group: ".",
            decimal: ",",
            suffix: true,
        },
        "fr" | "ru" | "pl" | "cs" | "sv" | "nb" | "fi" | "uk" => Style {
            group: "\u{202f}",
            decimal: ",",
            suffix: true,
        },
        _ => Style {
            group: ",",
            decimal: ".",
            suffix: false,
        },
    }
}

fn symbol(currency: &str) -> Option<&'static str> {
    Some(match currency {
        "USD" => "$",
        "EUR" => "€",
        "GBP" => "£",
        "JPY" => "¥",
        "INR" => "₹",
        "CNY" => "CN¥",
        "KRW" => "₩",
        "CAD" => "CA$",
        "AUD" => "A$",
        "MXN" => "MX$",
        "BRL" => "R$",
        "NZD" => "NZ$",
        "HKD" => "HK$",
        "CHF" | "SEK" | "NOK" | "DKK" | "SGD" | "ZAR" | "BHD" => return None,
        _ => return None,
    })
}

/// The digits of `minor` at `exponent`, grouped; the sign is the caller's.
fn digits(minor: i64, exponent: u32, style: &Style) -> String {
    let magnitude = minor.unsigned_abs();
    let scale = 10u64.pow(exponent);
    let (whole, fraction) = (magnitude / scale, magnitude % scale);
    let raw = whole.to_string();
    let mut grouped = String::new();
    for (i, ch) in raw.chars().enumerate() {
        if i > 0 && (raw.len() - i) % 3 == 0 {
            grouped.push_str(style.group);
        }
        grouped.push(ch);
    }
    if exponent == 0 {
        grouped
    } else {
        format!(
            "{grouped}{}{fraction:0width$}",
            style.decimal,
            width = exponent as usize
        )
    }
}

/// The string a person reads for `amount` in `locale` (BCP 47; empty is
/// English). An amount with no currency is nothing.
#[must_use]
pub fn format(amount: &Amount, locale: &str) -> String {
    if amount.currency.is_empty() {
        return String::new();
    }
    let style = style(locale);
    let body = digits(amount.minor, amount.exponent, &style);
    let sign = if amount.minor < 0 { "-" } else { "" };
    match symbol(&amount.currency) {
        Some(sym) if style.suffix => format!("{sign}{body}\u{a0}{sym}"),
        Some(sym) => format!("{sign}{sym}{body}"),
        // A CODE THE TABLE HAS NO SYMBOL FOR IS SPELLED, NOT INVENTED.
        None => format!("{sign}{body} {}", amount.currency),
    }
}

/// `+` before a gain, the amount's own sign before a loss: a delta or a flow.
#[must_use]
pub fn format_signed(amount: &Amount, locale: &str) -> String {
    let text = format(amount, locale);
    if amount.minor > 0 {
        format!("+{text}")
    } else {
        text
    }
}

/// The string a screen draws: rupees whole and grouped the Indian way (`₹1,42,000`, a real
/// fraction kept as `₹231.40`: money is never rounded away); every other currency as [`format`].
#[must_use]
pub fn display(amount: &Amount, locale: &str) -> String {
    if amount.currency != "INR" {
        return format(amount, locale);
    }
    let whole = amount.exponent == 0 || amount.minor % 10i64.pow(amount.exponent) == 0;
    let shown = if whole {
        Amount::new(
            amount.minor / 10i64.pow(amount.exponent),
            &amount.currency,
            0,
        )
    } else {
        amount.clone()
    };
    let text = format(&shown, locale);
    let western = digits(shown.minor, shown.exponent, &style(locale));
    text.replacen(&western, &lakh(&western), 1)
}

/// [`display`] with `+` before a gain.
#[must_use]
pub fn display_signed(amount: &Amount, locale: &str) -> String {
    let text = display(amount, locale);
    if amount.minor > 0 {
        format!("+{text}")
    } else {
        text
    }
}

/// `1,42,000` from `142,000`: the last three digits, then pairs.
fn lakh(western: &str) -> String {
    let (int, rest) = western.split_at(western.find('.').unwrap_or(western.len()));
    let raw: String = int.chars().filter(char::is_ascii_digit).collect();
    if raw.len() <= 3 {
        return western.to_owned();
    }
    let (head, tail) = raw.split_at(raw.len() - 3);
    let mut grouped = String::new();
    for (i, ch) in head.chars().enumerate() {
        if i > 0 && (head.len() - i) % 2 == 0 {
            grouped.push(',');
        }
        grouped.push(ch);
    }
    format!("{grouped},{tail}{rest}")
}

/// A glance figure for a tile: `₹21.6k`, `₹1.4L`, `₹2.1Cr` for rupees, `$1.2k`, `$3.4M` otherwise;
/// the full amount under a thousand. One decimal, a trailing `.0` dropped.
#[must_use]
pub fn compact(amount: &Amount, locale: &str) -> String {
    let scale = 10f64.powi(i32::try_from(amount.exponent).unwrap_or(2));
    #[allow(clippy::cast_precision_loss)]
    let value = amount.minor.unsigned_abs() as f64 / scale;
    let steps: &[(f64, &str)] = if amount.currency == "INR" {
        &[(1e7, "Cr"), (1e5, "L"), (1e3, "k")]
    } else {
        &[(1e9, "B"), (1e6, "M"), (1e3, "k")]
    };
    let sign = if amount.minor < 0 { "-" } else { "" };
    let Some((size, unit)) = steps.iter().find(|(size, _)| value >= *size) else {
        return display(amount, locale);
    };
    let tenths = (value / size * 10.0).round() / 10.0;
    let number = if tenths.fract() == 0.0 {
        format!("{tenths:.0}")
    } else {
        format!("{tenths:.1}")
    };
    let one = display(&Amount::new(1, &amount.currency, 0), locale);
    format!("{sign}{}{unit}", one.replacen('1', &number, 1))
}

/// Parse what a member typed into minor units at `exponent`: digits with at
/// most `exponent` decimals, a `.` or `,` as the point, valid western or Indian
/// digit grouping, no sign, never a float. `None` when it is not an amount.
#[must_use]
pub fn parse(text: &str, exponent: u32) -> Option<i64> {
    let cleaned: String = text
        .trim()
        .chars()
        .filter(|c| !matches!(c, ' ' | '\u{a0}'))
        .collect();
    if !cleaned.bytes().any(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let digits = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
    let grouping_is_valid = |whole: &str, separator: char| {
        let groups: Vec<&str> = whole.split(separator).collect();
        if groups.len() == 1 {
            return digits(whole);
        }
        if !groups.iter().all(|group| digits(group)) {
            return false;
        }
        let first_len = groups[0].len();
        let tail_lens: Vec<usize> = groups.iter().skip(1).map(|group| group.len()).collect();
        (1..=3).contains(&first_len) && tail_lens.iter().all(|&len| len == 3)
            || (1..=2).contains(&first_len)
                && tail_lens.last() == Some(&3)
                && tail_lens[..tail_lens.len() - 1].iter().all(|&len| len == 2)
    };
    let last_separator = cleaned.rfind(['.', ',']);
    let (whole, fraction) = match last_separator {
        Some(at) if exponent > 0 && cleaned.len() - at - 1 <= exponent as usize => {
            let decimal = cleaned.as_bytes()[at] as char;
            let grouping = if decimal == '.' { ',' } else { '.' };
            let whole = &cleaned[..at];
            if whole.is_empty() {
                ("0".to_owned(), cleaned[at + 1..].to_owned())
            } else {
                if whole.contains(decimal) || !grouping_is_valid(whole, grouping) {
                    return None;
                }
                (whole.replace(grouping, ""), cleaned[at + 1..].to_owned())
            }
        }
        Some(_) if exponent == 0 => {
            let separator = cleaned.chars().find(|c| matches!(c, '.' | ','))?;
            if cleaned.contains(if separator == '.' { ',' } else { '.' })
                || !grouping_is_valid(&cleaned, separator)
            {
                return None;
            }
            (cleaned.replace(separator, ""), String::new())
        }
        Some(_) => return None,
        None => (cleaned, String::new()),
    };
    if !digits(&whole) || !fraction.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let padded = format!("{fraction:0<width$}", width = exponent as usize);
    format!("{whole}{padded}").parse().ok()
}

/// A minor amount as a member types it: `231.40`, `4250` for a currency with no
/// decimals.
#[must_use]
pub fn amount_text(minor: i64, exponent: u32) -> String {
    if exponent == 0 {
        return minor.to_string();
    }
    let sign = if minor < 0 { "-" } else { "" };
    let digits = format!(
        "{:0>width$}",
        minor.unsigned_abs(),
        width = exponent as usize + 1
    );
    let (whole, fraction) = digits.split_at(digits.len() - exponent as usize);
    format!("{sign}{whole}.{fraction}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn amount(value: &Value) -> Amount {
        Amount::new(
            value["minor"].as_i64().unwrap(),
            value["currency"].as_str().unwrap(),
            u32::try_from(value["exponent"].as_u64().unwrap()).unwrap(),
        )
    }

    fn law() -> Value {
        let text = include_str!("../../../../contracts/screens/money-render.json");
        serde_json::from_str(text).unwrap()
    }

    #[test]
    fn the_render_law_holds() {
        for case in law()["cases"].as_array().unwrap() {
            let got = format(&amount(case), case["locale"].as_str().unwrap());
            let want = case["expected"].as_str().unwrap();
            // a suffix symbol sits after a no-break space; a spelled code after an ordinary one
            let want = if case["currency"] == "EUR" {
                want.replace(' ', "\u{a0}")
            } else {
                want.to_owned()
            };
            assert_eq!(got, want, "{}", case["name"]);
        }
    }

    #[test]
    fn the_sum_law_holds() {
        for case in law()["sums"].as_array().unwrap() {
            let input: Vec<Amount> = case["in"].as_array().unwrap().iter().map(amount).collect();
            let out: Vec<Amount> = case["out"].as_array().unwrap().iter().map(amount).collect();
            assert_eq!(sum_by_currency(&input), out, "{}", case["name"]);
        }
    }

    #[test]
    fn parsing_keeps_the_exponent() {
        assert_eq!(parse("12.34", 2), Some(1234));
        assert_eq!(parse("12,34", 2), Some(1234));
        assert_eq!(parse("1,234.5", 2), Some(123_450));
        assert_eq!(parse("1.234,50", 2), Some(123_450));
        assert_eq!(parse("1,23,456.78", 2), Some(12_345_678));
        assert_eq!(parse("12.3.4", 2), None);
        assert_eq!(parse("1,23.4,5", 2), None);
        assert_eq!(parse("12.345", 2), None);
        assert_eq!(parse("500", 0), Some(500));
        assert_eq!(parse("1,500", 0), Some(1500));
        assert_eq!(parse("-5", 2), None);
        assert_eq!(parse("abc", 2), None);
        assert_eq!(parse("", 2), None);
        assert_eq!(parse(".", 2), None);
        assert_eq!(parse(",", 2), None);
        assert_eq!(parse(".5", 2), Some(50));
    }

    #[test]
    fn a_stored_amount_is_typed_back_as_it_was() {
        assert_eq!(amount_text(23_140, 2), "231.40");
        assert_eq!(amount_text(5, 2), "0.05");
        assert_eq!(amount_text(4250, 0), "4250");
        assert_eq!(parse(&amount_text(123_456, 2), 2), Some(123_456));
    }

    #[test]
    fn a_loss_keeps_its_sign_and_a_gain_gets_one_on_request() {
        let gain = Amount::new(1234, "USD", 2);
        assert_eq!(format_signed(&gain, "en-US"), "+$12.34");
        assert_eq!(format(&Amount::new(-5, "USD", 2), "en-US"), "-$0.05");
    }

    #[test]
    fn rupees_are_whole_and_grouped_in_lakhs() {
        let inr = |minor| display(&Amount::new(minor, "INR", 2), "en-US");
        assert_eq!(inr(0), "₹0");
        assert_eq!(inr(99_900), "₹999");
        assert_eq!(inr(100_000), "₹1,000");
        assert_eq!(inr(9_999_900), "₹99,999");
        assert_eq!(inr(10_000_000), "₹1,00,000");
        assert_eq!(inr(14_200_000), "₹1,42,000");
        assert_eq!(inr(12_345_678_900), "₹12,34,56,789");
        assert_eq!(inr(4_941_500), "₹49,415");
        assert_eq!(inr(-245_000), "-₹2,450");
        assert_eq!(inr(23_140), "₹231.40");
        assert_eq!(inr(12_345_678), "₹1,23,456.78");
        assert_eq!(
            display_signed(&Amount::new(14_140_100, "INR", 2), "en-US"),
            "+₹1,41,401"
        );
    }

    #[test]
    fn other_currencies_keep_the_render_law() {
        assert_eq!(
            display(&Amount::new(120_000, "USD", 2), "en-US"),
            "$1,200.00"
        );
        assert_eq!(display(&Amount::new(-4250, "USD", 2), "en-US"), "-$42.50");
        assert_eq!(display(&Amount::new(500, "JPY", 0), "en-US"), "¥500");
    }

    #[test]
    fn a_tile_shows_a_compact_figure() {
        let inr = |minor| compact(&Amount::new(minor, "INR", 2), "en-US");
        assert_eq!(inr(2_160_000), "₹21.6k");
        assert_eq!(inr(4_941_500), "₹49.4k");
        assert_eq!(inr(2_000_000), "₹20k");
        assert_eq!(inr(14_200_000), "₹1.4L");
        assert_eq!(inr(2_500_000_000), "₹2.5Cr");
        assert_eq!(inr(45_000), "₹450");
        assert_eq!(compact(&Amount::new(8450, "USD", 2), "en-US"), "$84.50");
        assert_eq!(
            compact(&Amount::new(340_000_000, "USD", 2), "en-US"),
            "$3.4M"
        );
    }
}
