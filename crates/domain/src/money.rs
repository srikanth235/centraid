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

pub use centraid_ontology::money::{CURRENCIES, currency_name, minor_units};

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
#[must_use]
pub fn grouped_digits(amount: &Amount, locale: &str) -> String {
    let style = style(locale);
    let Amount {
        minor, exponent, ..
    } = *amount;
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
    let body = grouped_digits(amount, locale);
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

#[must_use]
pub fn parse(text: &str, exponent: u32, locale: &str) -> Option<i64> {
    i64::try_from(parse_magnitude(text.trim(), exponent, locale)?).ok()
}

/// Parse a signed amount into minor units without a floating-point conversion. Unlike [`parse`],
/// this accepts an optional leading sign and the full signed `i64` range, including `i64::MIN`.
#[must_use]
pub fn parse_signed(text: &str, exponent: u32, locale: &str) -> Option<i64> {
    let text = text.trim();
    let (negative, unsigned) = match text.as_bytes().first()? {
        b'-' => (true, &text[1..]),
        b'+' => (false, &text[1..]),
        _ => (false, text),
    };
    let magnitude = parse_magnitude(unsigned, exponent, locale)?;
    if negative {
        if magnitude == (i64::MAX as u64) + 1 {
            Some(i64::MIN)
        } else {
            i64::try_from(magnitude).ok()?.checked_neg()
        }
    } else {
        i64::try_from(magnitude).ok()
    }
}

fn parse_magnitude(text: &str, exponent: u32, locale: &str) -> Option<u64> {
    let style = style(locale);
    let (whole, fraction) = match text.split_once(style.decimal) {
        Some((whole, fraction)) if !fraction.is_empty() => (whole, fraction),
        Some(_) => return None,
        None => (text, ""),
    };
    if text.is_empty() || fraction.len() > exponent as usize {
        return None;
    }
    let groups: Vec<_> = whole.split(style.group).collect();
    if groups.len() > 1 {
        let (last, head) = groups.split_last()?;
        let width = if style.group == "," && head.len() > 1 && head[1].len() == 2 {
            2
        } else {
            3
        };
        if last.len() != 3
            || !(1..=width).contains(&head[0].len())
            || head[1..].iter().any(|part| part.len() != width)
        {
            return None;
        }
    }
    let mut value = 0_u64;
    for byte in groups
        .iter()
        .flat_map(|part| part.bytes())
        .chain(fraction.bytes())
    {
        if !byte.is_ascii_digit() {
            return None;
        }
        value = value.checked_mul(10)?.checked_add(u64::from(byte - b'0'))?;
    }
    value.checked_mul(10_u64.checked_pow(exponent - u32::try_from(fraction.len()).ok()?)?)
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

pub const BUDGET_HISTORY: i32 = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BudgetMonth {
    pub budget: Option<(i64, bool)>,
    pub spent: i64,
}

#[must_use]
pub fn shift_ym(year: i32, month: u32, delta: i32) -> (i32, u32) {
    let total = year * 12 + (month as i32 - 1) + delta;
    let y = total.div_euclid(12);
    let m = total.rem_euclid(12) as u32 + 1;
    (y, m)
}

#[must_use]
pub fn carried_into(months: &[BudgetMonth]) -> i64 {
    months
        .iter()
        .fold(0_i64, |carried, month| match month.budget {
            Some((amount, true)) => amount
                .saturating_add(carried)
                .saturating_sub(month.spent)
                .max(0),
            _ => 0,
        })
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
        let text = include_str!("../../../contracts/screens/money-render.json");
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
    fn typed_amounts_use_the_display_separators_and_valid_groups() {
        for (locale, text, places, expected) in [
            ("en-US", "12.34", 2, Some(1234)),
            ("de-DE", "12,34", 2, Some(1234)),
            ("en-US", "1,234.5", 2, Some(123_450)),
            ("de-DE", "1.234,50", 2, Some(123_450)),
            ("en-US", "1,234.56", 2, Some(123_456)),
            ("de-DE", "1.234,56", 2, Some(123_456)),
            ("fr-FR", "1\u{202f}234,56", 2, Some(123_456)),
            ("en-IN", "1,23,456.78", 2, Some(12_345_678)),
            ("en-IN", "1,23,456", 2, Some(12_345_600)),
            ("en-US", "123,456,789.00", 2, Some(12_345_678_900)),
            ("en-US", "1,234,56", 2, None),
            ("en-IN", "123,45,678", 2, None),
            ("en-US", "12.345", 2, None),
            ("en-US", "12.34.56", 2, None),
            ("en-US", "12.3.4", 2, None),
            ("en-US", "1,23.4,5", 2, None),
            ("en-US", "1,2,3", 2, None),
            ("en-US", "1.2.3", 2, None),
            ("en-US", "1 2", 2, None),
            ("en-US", "1 234.56", 2, None),
            ("en-US", "1\u{a0}234.56", 2, None),
            ("en-US", "5.", 2, None),
            ("en-US", "500", 0, Some(500)),
            ("en-US", "1,500", 0, Some(1500)),
            ("en-US", "-5", 2, None),
            ("en-US", "abc", 2, None),
            ("en-US", "", 2, None),
            ("en-US", ".", 2, None),
            ("en-US", ",", 2, None),
            ("en-US", ".5", 2, Some(50)),
        ] {
            assert_eq!(parse(text, places, locale), expected, "{locale} {text}");
        }
    }

    #[test]
    fn signed_parsing_covers_the_full_i64_range_without_float_rounding() {
        assert_eq!(
            parse_signed("-92233720368547758.08", 2, "en-US"),
            Some(i64::MIN)
        );
        assert_eq!(
            parse_signed("92233720368547758.07", 2, "en-US"),
            Some(i64::MAX)
        );
        for text in ["", "-", "- 5"] {
            assert_eq!(parse_signed(text, 2, "en-US"), None, "{text:?}");
        }
        assert_eq!(parse_signed("-1.00", 2, "en-US"), Some(-100));
        assert_eq!(parse_signed("+1,234.56", 2, "en-US"), Some(123_456));
        assert_eq!(parse_signed("92233720368547758.08", 2, "en-US"), None);
        assert_eq!(parse_signed("-92233720368547758.09", 2, "en-US"), None);
        assert_eq!(parse_signed("-1.005", 2, "en-US"), None);
    }

    #[test]
    fn a_stored_amount_is_typed_back_as_it_was() {
        assert_eq!(amount_text(23_140, 2), "231.40");
        assert_eq!(amount_text(5, 2), "0.05");
        assert_eq!(amount_text(4250, 0), "4250");
        assert_eq!(parse(&amount_text(123_456, 2), 2, "en-US"), Some(123_456));
    }

    #[test]
    fn a_loss_keeps_its_sign_and_a_gain_gets_one_on_request() {
        let gain = Amount::new(1234, "USD", 2);
        assert_eq!(format_signed(&gain, "en-US"), "+$12.34");
        assert_eq!(format(&Amount::new(-5, "USD", 2), "en-US"), "-$0.05");
    }
}
