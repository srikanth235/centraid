use centraid_domain::money::{Amount, format, grouped_digits};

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
    let western = grouped_digits(&shown, "en-IN");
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rupees_are_whole_and_grouped_in_lakhs() {
        let inr = |minor| display(&Amount::new(minor, "INR", 2), "en-US");
        for locale in ["de-DE", "fr-FR"] {
            let amount = Amount::new(12_345_678, "INR", 2);
            assert_eq!(display(&amount, locale), format(&amount, locale));
        }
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
