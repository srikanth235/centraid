use centraid_ontology::money::{currency_name, minor_units};
use rusqlite::{Connection, OptionalExtension};

use crate::error::{Result, VaultError};

use super::NOT_A_CURRENCY;
pub const FLOWS: [&str; 2] = ["in", "out"];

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

#[must_use]
pub fn decimal(minor: i64, currency: &str) -> String {
    amount_text(minor, minor_units(currency).into())
}

#[must_use]
pub fn magnitude(minor: i64, currency: &str) -> String {
    decimal(minor, currency).trim_start_matches('-').to_owned()
}

#[must_use]
pub fn flow(minor: i64) -> &'static str {
    if minor < 0 { FLOWS[1] } else { FLOWS[0] }
}

#[derive(Clone, Copy, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub(in crate::commands) enum Flow {
    In,
    Out,
}

impl Flow {
    pub(in crate::commands) fn of(minor: i64) -> Self {
        if minor < 0 { Self::Out } else { Self::In }
    }

    pub(in crate::commands) fn amount(self, raw: &str, currency: &str) -> Result<i64> {
        if currency_name(currency).is_none() {
            return Err(VaultError::Refused {
                sentence: NOT_A_CURRENCY.into(),
            });
        }
        let digits = usize::from(minor_units(currency));
        let (whole, fraction) = match raw.split_once('.') {
            Some((_, "")) => return Err(invalid()),
            Some(parts) => parts,
            None => (raw, ""),
        };
        if whole.is_empty() || fraction.len() > digits {
            return Err(invalid());
        }
        let mut value = 0_i64;
        for digit in whole.bytes().chain(fraction.bytes()) {
            if !digit.is_ascii_digit() {
                return Err(invalid());
            }
            let digit = i64::from(digit - b'0');
            value = value
                .checked_mul(10)
                .and_then(|v| match self {
                    Self::In => v.checked_add(digit),
                    Self::Out => v.checked_sub(digit),
                })
                .ok_or_else(invalid)?;
        }
        for _ in fraction.len()..digits {
            value = value.checked_mul(10).ok_or_else(invalid)?;
        }
        Ok(value)
    }

    pub(in crate::commands) fn restate(self, minor: i64, from: &str, to: &str) -> Result<i64> {
        let amount = magnitude(minor, from);
        let amount = if amount.contains('.') {
            amount.trim_end_matches('0').trim_end_matches('.')
        } else {
            &amount
        };
        self.amount(amount, to)
    }
}

fn invalid() -> VaultError {
    VaultError::Refused {
        sentence: "Enter a valid amount for that currency.".into(),
    }
}

pub(in crate::commands) fn parse(raw: &str, currency: &str) -> Result<i64> {
    Flow::In.amount(raw, currency)
}

pub(in crate::commands) fn signed(raw: &str, currency: &str) -> Result<i64> {
    match raw.strip_prefix('-') {
        Some(raw) => Flow::Out.amount(raw, currency),
        None => parse(raw, currency),
    }
}

pub(in crate::commands) fn account_currency(connection: &Connection, id: &str) -> Result<String> {
    let missing = || VaultError::Refused {
        sentence: "That account is no longer here.".into(),
    };
    let id = crate::id::try_parse_id_bytes(id).ok_or_else(missing)?;
    connection
        .query_row("SELECT currency FROM account WHERE id = ?1", [id], |row| {
            row.get(0)
        })
        .optional()?
        .ok_or_else(missing)
}

pub(in crate::commands) fn checked(result: Result<Option<String>>) -> Result<Option<String>> {
    match result {
        Err(VaultError::Refused { sentence }) => Ok(Some(sentence)),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimal_commands_round_trip_without_floating_point_or_rounding() {
        for currency in ["JPY", "USD", "KWD", "CLF"] {
            for n in [
                i64::MIN,
                -9_007_199_254_740_993,
                -1,
                0,
                1,
                9_007_199_254_740_993,
                i64::MAX,
            ] {
                assert_eq!(signed(&decimal(n, currency), currency).unwrap(), n);
                assert_eq!(
                    Flow::of(n)
                        .amount(&magnitude(n, currency), currency)
                        .unwrap(),
                    n
                );
            }
        }
        for raw in [
            "-1",
            "+1",
            "",
            " ",
            " 1",
            "1.",
            ".3",
            "10.2e1",
            "1.000",
            "5,00",
            "1.2.3",
            "０",
            "92233720368547758.08",
        ] {
            assert!(parse(raw, "USD").is_err(), "{raw}");
        }
        assert!(signed("-92233720368547758.09", "USD").is_err());
        assert!(parse("1.0", "JPY").is_err());
        assert!(parse("1", "ZZZ").is_err());
    }
}
