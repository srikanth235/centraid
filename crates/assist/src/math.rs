use crate::turn_render::spoken_date;
use std::fmt;

use centraid_domain::money::{Amount, format as format_money, minor_units};
use jiff::ToSpan;
use jiff::civil::Date;
use serde::{Deserialize, Serialize};

use crate::ast::ArithOp;
use crate::temporal::weekday_name_of;

const SCALE: i128 = 1_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Decimal {
    scaled: i128,
}

impl Decimal {
    pub const ZERO: Self = Self { scaled: 0 };
    pub const ONE: Self = Self { scaled: SCALE };
    pub const HUNDRED: Self = Self {
        scaled: 100 * SCALE,
    };

    pub fn parse(raw: &str) -> Option<Self> {
        let s = raw.trim().replace([',', '_'], "");
        if s.is_empty() {
            return None;
        }
        let (neg, rest) = if let Some(r) = s.strip_prefix('-') {
            (true, r)
        } else if let Some(r) = s.strip_prefix('+') {
            (false, r)
        } else {
            (false, s.as_str())
        };
        let mut parts = rest.split('.');
        let whole_str = parts.next()?;
        let frac_str = parts.next();
        if parts.next().is_some() {
            return None;
        }
        let whole: i128 = if whole_str.is_empty() {
            0
        } else {
            whole_str.parse().ok()?
        };
        let frac: i128 = if let Some(f) = frac_str {
            if f.is_empty() {
                0
            } else {
                let mut padded = f.chars().take(6).collect::<String>();
                while padded.len() < 6 {
                    padded.push('0');
                }
                padded.parse().ok()?
            }
        } else {
            0
        };
        let scaled = whole.checked_mul(SCALE)?.checked_add(frac)?;
        Some(Self {
            scaled: if neg { -scaled } else { scaled },
        })
    }

    #[must_use]
    pub const fn from_i64(n: i64) -> Self {
        Self {
            scaled: (n as i128) * SCALE,
        }
    }

    #[must_use]
    pub const fn from_u64(n: u64) -> Self {
        Self {
            scaled: (n as i128) * SCALE,
        }
    }

    pub fn from_f64(v: f64) -> Option<Self> {
        if !v.is_finite() {
            return None;
        }
        let scaled = (v * (SCALE as f64)).round();
        if scaled < (i128::MIN as f64) || scaled > (i128::MAX as f64) {
            return None;
        }
        Some(Self {
            scaled: scaled as i128,
        })
    }

    #[must_use]
    pub fn from_minor(minor: i64, exponent: u32) -> Self {
        let denom = 10_i128.pow(exponent);
        let num = (minor as i128).saturating_mul(SCALE);
        let sign = if num >= 0 { 1 } else { -1 };
        let half = (denom / 2) * sign;
        Self {
            scaled: num.saturating_add(half) / denom,
        }
    }

    #[must_use]
    pub fn to_minor(self, exponent: u32) -> i64 {
        let factor = 10_i128.pow(exponent);
        let prod = self.scaled.saturating_mul(factor);
        let half = if prod >= 0 { SCALE / 2 } else { -(SCALE / 2) };
        let rounded = prod.saturating_add(half) / SCALE;
        i64::try_from(rounded).unwrap_or(if rounded >= 0 { i64::MAX } else { i64::MIN })
    }

    #[must_use]
    pub const fn is_zero(self) -> bool {
        self.scaled == 0
    }

    #[must_use]
    pub const fn negate(self) -> Option<Self> {
        match self.scaled.checked_neg() {
            Some(s) => Some(Self { scaled: s }),
            None => None,
        }
    }

    pub fn checked_i64_rounded(self) -> Option<i64> {
        let half = if self.scaled >= 0 {
            SCALE / 2
        } else {
            -(SCALE / 2)
        };
        let whole = self.scaled.checked_add(half)? / SCALE;
        i64::try_from(whole).ok()
    }

    pub fn checked_add(self, rhs: Self) -> Option<Self> {
        Some(Self {
            scaled: self.scaled.checked_add(rhs.scaled)?,
        })
    }

    pub fn checked_sub(self, rhs: Self) -> Option<Self> {
        Some(Self {
            scaled: self.scaled.checked_sub(rhs.scaled)?,
        })
    }

    pub fn checked_mul(self, rhs: Self) -> Option<Self> {
        let prod = self.scaled.checked_mul(rhs.scaled)?;
        let half = if prod >= 0 { SCALE / 2 } else { -(SCALE / 2) };
        Some(Self {
            scaled: prod.checked_add(half)? / SCALE,
        })
    }

    pub fn checked_div(self, rhs: Self) -> Option<Self> {
        if rhs.scaled == 0 {
            return None;
        }
        let num = self.scaled.checked_mul(SCALE)?;
        let sign = if (num >= 0) == (rhs.scaled >= 0) {
            1
        } else {
            -1
        };
        let half = (rhs.scaled.abs() / 2) * sign;
        Some(Self {
            scaled: num.checked_add(half)? / rhs.scaled,
        })
    }

    pub fn percent_of(self, base: Self) -> Option<Self> {
        base.checked_mul(self)?.checked_div(Self::HUNDRED)
    }

    pub fn checked_sqrt(self) -> Option<Self> {
        if self.scaled < 0 {
            return None;
        }
        if self.scaled == 0 {
            return Some(Self::ZERO);
        }
        let n = u128::try_from(self.scaled)
            .ok()?
            .checked_mul(SCALE as u128)?;
        let shift = (128 - n.leading_zeros()).div_ceil(2);
        let mut x = 1u128 << shift;
        loop {
            let y = (x + n / x) / 2;
            if y >= x {
                break;
            }
            x = y;
        }
        i128::try_from(x).ok().map(|scaled| Self { scaled })
    }

    #[must_use]
    pub fn format_human(self) -> String {
        let neg = self.scaled < 0;
        let abs = self.scaled.unsigned_abs();
        let rounded_cents = (abs + 5_000) / 10_000;
        let whole = rounded_cents / 100;
        let cents = rounded_cents % 100;
        let whole_str = format_grouped(whole);
        let sign = if neg && rounded_cents != 0 { "-" } else { "" };
        if cents == 0 {
            format!("{sign}{whole_str}")
        } else if cents.is_multiple_of(10) {
            format!("{sign}{whole_str}.{}", cents / 10)
        } else {
            format!("{sign}{whole_str}.{cents:02}")
        }
    }
}

fn format_grouped(n: u128) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (idx, ch) in digits.chars().rev().enumerate() {
        if idx > 0 && idx % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out.chars().rev().collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum DimUnit {
    Percent,
    M,
    Km,
    Cm,
    In,
    Ft,
    Mi,
    G,
    Kg,
    Oz,
    Lb,
    Ml,
    L,
    Cup,
    FlOz,
    C,
    F,
    S,
    Min,
    Hr,
    Day,
    Week,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UnitFamily {
    Percent,
    Length,
    Mass,
    Volume,
    Temperature,
    Duration,
}

impl DimUnit {
    pub const ALL_PHYSICAL_CANONICAL: &'static [&'static str] = &[
        "km", "mi", "m", "ft", "cm", "in", "kg", "lb", "g", "oz", "l", "ml", "cup", "fl_oz", "c",
        "f", "s", "min", "hr", "days", "weeks",
    ];

    pub const ALL_TARGET_CANONICAL: &'static [&'static str] = &[
        "%", "km", "mi", "m", "ft", "cm", "in", "kg", "lb", "g", "oz", "l", "ml", "cup", "fl_oz",
        "c", "f", "s", "min", "hr", "days", "weeks",
    ];

    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "%" | "percent" | "pct" => Some(Self::Percent),
            "m" | "meter" | "meters" | "metre" | "metres" => Some(Self::M),
            "km" | "kilometer" | "kilometers" | "kilometre" | "kilometres" => Some(Self::Km),
            "cm" | "centimeter" | "centimeters" | "centimetre" | "centimetres" => Some(Self::Cm),
            "in" | "inch" | "inches" => Some(Self::In),
            "ft" | "foot" | "feet" => Some(Self::Ft),
            "mi" | "mile" | "miles" => Some(Self::Mi),
            "g" | "gram" | "grams" | "gramme" | "grammes" => Some(Self::G),
            "kg" | "kilogram" | "kilograms" | "kilogramme" | "kilogrammes" | "kilo" | "kilos" => {
                Some(Self::Kg)
            }
            "oz" | "ounce" | "ounces" => Some(Self::Oz),
            "lb" | "lbs" | "pound" | "pounds" => Some(Self::Lb),
            "ml" | "milliliter" | "milliliters" | "millilitre" | "millilitres" => Some(Self::Ml),
            "l" | "liter" | "liters" | "litre" | "litres" => Some(Self::L),
            "cup" | "cups" => Some(Self::Cup),
            "fl_oz" | "fl oz" | "floz" | "fluid ounce" | "fluid ounces" => Some(Self::FlOz),
            "c" | "celsius" | "centigrade" => Some(Self::C),
            "f" | "fahrenheit" => Some(Self::F),
            "s" | "sec" | "secs" | "second" | "seconds" => Some(Self::S),
            "min" | "mins" | "minute" | "minutes" => Some(Self::Min),
            "hr" | "hrs" | "hour" | "hours" => Some(Self::Hr),
            "day" | "days" => Some(Self::Day),
            "week" | "weeks" => Some(Self::Week),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Percent => "%",
            Self::M => "m",
            Self::Km => "km",
            Self::Cm => "cm",
            Self::In => "in",
            Self::Ft => "ft",
            Self::Mi => "mi",
            Self::G => "g",
            Self::Kg => "kg",
            Self::Oz => "oz",
            Self::Lb => "lb",
            Self::Ml => "ml",
            Self::L => "l",
            Self::Cup => "cup",
            Self::FlOz => "fl_oz",
            Self::C => "c",
            Self::F => "f",
            Self::S => "s",
            Self::Min => "min",
            Self::Hr => "hr",
            Self::Day => "days",
            Self::Week => "weeks",
        }
    }

    const fn family(self) -> UnitFamily {
        match self {
            Self::Percent => UnitFamily::Percent,
            Self::M | Self::Km | Self::Cm | Self::In | Self::Ft | Self::Mi => UnitFamily::Length,
            Self::G | Self::Kg | Self::Oz | Self::Lb => UnitFamily::Mass,
            Self::Ml | Self::L | Self::Cup | Self::FlOz => UnitFamily::Volume,
            Self::C | Self::F => UnitFamily::Temperature,
            Self::S | Self::Min | Self::Hr | Self::Day | Self::Week => UnitFamily::Duration,
        }
    }

    const fn linear_base_factor(self) -> Option<&'static str> {
        match self {
            Self::M => Some("1"),
            Self::Km => Some("1000"),
            Self::Cm => Some("0.01"),
            Self::In => Some("0.0254"),
            Self::Ft => Some("0.3048"),
            Self::Mi => Some("1609.344"),
            Self::G => Some("1"),
            Self::Kg => Some("1000"),
            Self::Oz => Some("28.349523"),
            Self::Lb => Some("453.59237"),
            Self::Ml => Some("1"),
            Self::L => Some("1000"),
            Self::Cup => Some("236.588237"),
            Self::FlOz => Some("29.573530"),
            Self::S => Some("1"),
            Self::Min => Some("60"),
            Self::Hr => Some("3600"),
            Self::Day => Some("86400"),
            Self::Week => Some("604800"),
            Self::Percent | Self::C | Self::F => None,
        }
    }

    #[must_use]
    pub const fn rate_denominator(self) -> &'static str {
        match self {
            Self::Day => "day",
            Self::Week => "week",
            Self::Hr => "hour",
            Self::Min => "minute",
            Self::S => "second",
            other => other.as_str(),
        }
    }

    pub fn convert_value(self, value: Decimal, to: Self) -> Result<Decimal, String> {
        let overflow =
            || "That calculation couldn't compute within safe numeric bounds.".to_owned();
        if self == to {
            return Ok(value);
        }
        if self.family() != to.family() {
            return Err(format!(
                "I can't convert {} to {}.",
                self.as_str(),
                to.as_str()
            ));
        }
        if self.family() == UnitFamily::Temperature {
            let nine = Decimal::from_i64(9);
            let five = Decimal::from_i64(5);
            let thirty_two = Decimal::from_i64(32);
            return match (self, to) {
                (Self::C, Self::F) => value
                    .checked_mul(nine)
                    .and_then(|v| v.checked_div(five))
                    .and_then(|v| v.checked_add(thirty_two))
                    .ok_or_else(overflow),
                (Self::F, Self::C) => value
                    .checked_sub(thirty_two)
                    .and_then(|v| v.checked_mul(five))
                    .and_then(|v| v.checked_div(nine))
                    .ok_or_else(overflow),
                _ => Err(format!(
                    "I can't convert {} to {}.",
                    self.as_str(),
                    to.as_str()
                )),
            };
        }
        let fm =
            Decimal::parse(self.linear_base_factor().ok_or_else(overflow)?).ok_or_else(overflow)?;
        let tm =
            Decimal::parse(to.linear_base_factor().ok_or_else(overflow)?).ok_or_else(overflow)?;
        value
            .checked_mul(fm)
            .and_then(|v| v.checked_div(tm))
            .ok_or_else(overflow)
    }
}

impl fmt::Display for DimUnit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Quantity {
    Number(Decimal),
    Percent(Decimal),
    Money { amount: Decimal, currency: String },
    Physical { value: Decimal, unit: DimUnit },
    Count { value: Decimal, noun: String },
    Date(Date),
    WeekdayName { date: Date, weekday: String },
    Rate { numerator: Box<Self>, per: String },
}

impl Quantity {
    pub fn negate(self) -> Result<Self, String> {
        let overflow =
            || "That calculation couldn't compute within safe numeric bounds.".to_owned();
        match self {
            Self::Number(d) => Ok(Self::Number(d.negate().ok_or_else(overflow)?)),
            Self::Percent(d) => Ok(Self::Percent(d.negate().ok_or_else(overflow)?)),
            Self::Money { amount, currency } => Ok(Self::Money {
                amount: amount.negate().ok_or_else(overflow)?,
                currency,
            }),
            Self::Physical { value, unit } => Ok(Self::Physical {
                value: value.negate().ok_or_else(overflow)?,
                unit,
            }),
            Self::Count { value, noun } => Ok(Self::Count {
                value: value.negate().ok_or_else(overflow)?,
                noun,
            }),
            Self::Rate { numerator, per } => Ok(Self::Rate {
                numerator: Box::new(numerator.negate()?),
                per,
            }),
            Self::Date(_) | Self::WeekdayName { .. } => {
                Err("A calendar date cannot be negated.".to_owned())
            }
        }
    }

    pub fn in_unit(self, target: DimUnit) -> Result<Self, String> {
        let overflow =
            || "That calculation couldn't compute within safe numeric bounds.".to_owned();
        if target == DimUnit::Percent {
            return match self {
                Self::Percent(p) => Ok(Self::Percent(p)),
                Self::Number(n) => Ok(Self::Percent(
                    n.checked_mul(Decimal::HUNDRED).ok_or_else(overflow)?,
                )),
                other => Err(format!(
                    "Cannot express {} as a percentage directly.",
                    other.format_human()
                )),
            };
        }
        match self {
            Self::Physical { value, unit } => Ok(Self::Physical {
                value: unit.convert_value(value, target)?,
                unit: target,
            }),
            Self::Number(_) => Err(format!(
                "Cannot convert a unitless number to {} without a source unit.",
                target.as_str()
            )),
            other => Err(format!(
                "Cannot convert {} to {}.",
                other.format_human(),
                target.as_str()
            )),
        }
    }

    pub fn weekday(self) -> Result<Self, String> {
        match self {
            Self::Date(date) => {
                let iso = format!("{date}");
                let wd = weekday_name_of(&iso)
                    .ok_or_else(|| format!("I couldn't resolve the weekday for {date}."))?;
                Ok(Self::WeekdayName {
                    date,
                    weekday: wd.to_owned(),
                })
            }
            Self::WeekdayName { date, weekday } => Ok(Self::WeekdayName { date, weekday }),
            _ => Err("weekday() expects a calendar date.".to_owned()),
        }
    }

    pub fn sqrt(self) -> Result<Self, String> {
        match self {
            Self::Number(d) => d.checked_sqrt().map(Self::Number).ok_or_else(|| {
                "I can only take the square root of a non-negative number.".to_owned()
            }),
            other => Err(format!(
                "I can only take the square root of a plain number, not {}.",
                other.format_human()
            )),
        }
    }

    pub fn date_from_prefix(raw: &str) -> Option<Self> {
        let short = raw.get(..10)?;
        let d = short.parse::<jiff::civil::Date>().ok()?;
        Some(Self::Date(d))
    }

    pub fn apply_binary(op: ArithOp, lhs: Self, rhs: Self) -> Result<Self, String> {
        match op {
            ArithOp::Add => Self::add(lhs, rhs),
            ArithOp::Sub => Self::sub(lhs, rhs),
            ArithOp::Mul => Self::mul(lhs, rhs),
            ArithOp::Div => Self::div(lhs, rhs),
        }
    }

    fn add(lhs: Self, rhs: Self) -> Result<Self, String> {
        let overflow =
            || "That calculation couldn't compute within safe numeric bounds.".to_owned();
        match (lhs, rhs) {
            (Self::Number(a), Self::Number(b)) => {
                Ok(Self::Number(a.checked_add(b).ok_or_else(overflow)?))
            }
            (Self::Number(a), Self::Percent(p)) => {
                let delta = p.percent_of(a).ok_or_else(overflow)?;
                Ok(Self::Number(a.checked_add(delta).ok_or_else(overflow)?))
            }
            (Self::Percent(a), Self::Percent(b)) => {
                Ok(Self::Percent(a.checked_add(b).ok_or_else(overflow)?))
            }
            (
                Self::Money {
                    amount: a,
                    currency: c1,
                },
                Self::Money {
                    amount: b,
                    currency: c2,
                },
            ) => {
                if c1 != c2 {
                    return Err(format!(
                        "Cannot add amounts in different currencies ({c1} and {c2})."
                    ));
                }
                Ok(Self::Money {
                    amount: a.checked_add(b).ok_or_else(overflow)?,
                    currency: c1,
                })
            }
            (
                Self::Money {
                    amount: a,
                    currency,
                },
                Self::Number(b),
            )
            | (
                Self::Number(b),
                Self::Money {
                    amount: a,
                    currency,
                },
            ) => Ok(Self::Money {
                amount: a.checked_add(b).ok_or_else(overflow)?,
                currency,
            }),
            (
                Self::Money {
                    amount: a,
                    currency,
                },
                Self::Percent(p),
            ) => {
                let delta = p.percent_of(a).ok_or_else(overflow)?;
                Ok(Self::Money {
                    amount: a.checked_add(delta).ok_or_else(overflow)?,
                    currency,
                })
            }
            (Self::Physical { value: a, unit: u1 }, Self::Physical { value: b, unit: u2 }) => {
                if u1.family() == UnitFamily::Temperature {
                    return Err("Cannot add temperatures directly.".to_owned());
                }
                let b_conv = u2.convert_value(b, u1)?;
                Ok(Self::Physical {
                    value: a.checked_add(b_conv).ok_or_else(overflow)?,
                    unit: u1,
                })
            }
            (Self::Physical { value: a, unit }, Self::Percent(p)) => {
                let delta = p.percent_of(a).ok_or_else(overflow)?;
                Ok(Self::Physical {
                    value: a.checked_add(delta).ok_or_else(overflow)?,
                    unit,
                })
            }
            (Self::Count { value: a, noun: n1 }, Self::Count { value: b, noun: n2 }) => {
                if !n1.eq_ignore_ascii_case(&n2) {
                    return Err(format!("Cannot add {n1} and {n2}."));
                }
                Ok(Self::Count {
                    value: a.checked_add(b).ok_or_else(overflow)?,
                    noun: n1,
                })
            }
            (Self::Count { value: a, noun }, Self::Number(b))
            | (Self::Number(b), Self::Count { value: a, noun }) => Ok(Self::Count {
                value: a.checked_add(b).ok_or_else(overflow)?,
                noun,
            }),
            (Self::Date(d), Self::Physical { value, unit })
            | (Self::Physical { value, unit }, Self::Date(d)) => shift_date(d, value, unit, 1),
            (Self::Date(_), _) | (_, Self::Date(_)) => {
                Err("I couldn't combine a calendar date with that measurement. Try asking for the lookup on its own.".to_owned())
            }
            (
                Self::Rate {
                    numerator: n1,
                    per: p1,
                },
                Self::Rate {
                    numerator: n2,
                    per: p2,
                },
            ) if p1 == p2 => Ok(Self::Rate {
                numerator: Box::new(Self::add(*n1, *n2)?),
                per: p1,
            }),
            _ => Err("Those values cannot be added together.".to_owned()),
        }
    }

    fn sub(lhs: Self, rhs: Self) -> Result<Self, String> {
        let overflow =
            || "That calculation couldn't compute within safe numeric bounds.".to_owned();
        match (lhs, rhs) {
            (Self::Number(a), Self::Number(b)) => {
                Ok(Self::Number(a.checked_sub(b).ok_or_else(overflow)?))
            }
            (Self::Number(a), Self::Percent(p)) => {
                let delta = p.percent_of(a).ok_or_else(overflow)?;
                Ok(Self::Number(a.checked_sub(delta).ok_or_else(overflow)?))
            }
            (Self::Percent(a), Self::Percent(b)) => {
                Ok(Self::Percent(a.checked_sub(b).ok_or_else(overflow)?))
            }
            (
                Self::Money {
                    amount: a,
                    currency: c1,
                },
                Self::Money {
                    amount: b,
                    currency: c2,
                },
            ) => {
                if c1 != c2 {
                    return Err(format!(
                        "Cannot subtract amounts in different currencies ({c1} and {c2})."
                    ));
                }
                Ok(Self::Money {
                    amount: a.checked_sub(b).ok_or_else(overflow)?,
                    currency: c1,
                })
            }
            (
                Self::Money {
                    amount: a,
                    currency,
                },
                Self::Number(b),
            ) => Ok(Self::Money {
                amount: a.checked_sub(b).ok_or_else(overflow)?,
                currency,
            }),
            (
                Self::Number(a),
                Self::Money {
                    amount: b,
                    currency,
                },
            ) => Ok(Self::Money {
                amount: a.checked_sub(b).ok_or_else(overflow)?,
                currency,
            }),
            (
                Self::Money {
                    amount: a,
                    currency,
                },
                Self::Percent(p),
            ) => {
                let delta = p.percent_of(a).ok_or_else(overflow)?;
                Ok(Self::Money {
                    amount: a.checked_sub(delta).ok_or_else(overflow)?,
                    currency,
                })
            }
            (Self::Physical { value: a, unit: u1 }, Self::Physical { value: b, unit: u2 }) => {
                if u1.family() == UnitFamily::Temperature && u1 == u2 {
                    return Ok(Self::Physical {
                        value: a.checked_sub(b).ok_or_else(overflow)?,
                        unit: u1,
                    });
                }
                if u1.family() == UnitFamily::Temperature {
                    return Err(
                        "Convert temperatures to the same scale before subtracting.".to_owned()
                    );
                }
                let b_conv = u2.convert_value(b, u1)?;
                Ok(Self::Physical {
                    value: a.checked_sub(b_conv).ok_or_else(overflow)?,
                    unit: u1,
                })
            }
            (Self::Count { value: a, noun: n1 }, Self::Count { value: b, noun: n2 }) => {
                if !n1.eq_ignore_ascii_case(&n2) {
                    return Err(format!("Cannot subtract {n2} from {n1}."));
                }
                Ok(Self::Count {
                    value: a.checked_sub(b).ok_or_else(overflow)?,
                    noun: n1,
                })
            }
            (Self::Count { value: a, noun }, Self::Number(b)) => Ok(Self::Count {
                value: a.checked_sub(b).ok_or_else(overflow)?,
                noun,
            }),
            (Self::Number(a), Self::Count { value: b, noun }) => Ok(Self::Count {
                value: a.checked_sub(b).ok_or_else(overflow)?,
                noun,
            }),
            (Self::Date(d1), Self::Date(d2)) => {
                let days = d2
                    .until(d1)
                    .map(|s| i64::from(s.get_days()))
                    .map_err(|e| e.to_string())?;
                Ok(Self::Physical {
                    value: Decimal::from_i64(days),
                    unit: DimUnit::Day,
                })
            }
            (Self::Date(d), Self::Physical { value, unit }) => shift_date(d, value, unit, -1),
            (Self::Date(_), _) | (_, Self::Date(_)) => {
                Err("I couldn't combine a calendar date with that measurement. Try asking for the lookup on its own.".to_owned())
            }
            (
                Self::Rate {
                    numerator: n1,
                    per: p1,
                },
                Self::Rate {
                    numerator: n2,
                    per: p2,
                },
            ) if p1 == p2 => Ok(Self::Rate {
                numerator: Box::new(Self::sub(*n1, *n2)?),
                per: p1,
            }),
            _ => Err("Those values cannot be subtracted.".to_owned()),
        }
    }

    fn mul(lhs: Self, rhs: Self) -> Result<Self, String> {
        let overflow =
            || "That calculation couldn't compute within safe numeric bounds.".to_owned();
        match (lhs, rhs) {
            (Self::Number(a), Self::Number(b)) => {
                Ok(Self::Number(a.checked_mul(b).ok_or_else(overflow)?))
            }
            (Self::Percent(p), Self::Number(x)) | (Self::Number(x), Self::Percent(p)) => {
                Ok(Self::Number(p.percent_of(x).ok_or_else(overflow)?))
            }
            (Self::Percent(p), Self::Money { amount, currency })
            | (Self::Money { amount, currency }, Self::Percent(p)) => Ok(Self::Money {
                amount: p.percent_of(amount).ok_or_else(overflow)?,
                currency,
            }),
            (Self::Percent(p), Self::Physical { value, unit })
            | (Self::Physical { value, unit }, Self::Percent(p)) => Ok(Self::Physical {
                value: p.percent_of(value).ok_or_else(overflow)?,
                unit,
            }),
            (Self::Percent(p), Self::Count { value, noun })
            | (Self::Count { value, noun }, Self::Percent(p)) => Ok(Self::Count {
                value: p.percent_of(value).ok_or_else(overflow)?,
                noun,
            }),
            (Self::Number(k), Self::Money { amount, currency })
            | (Self::Money { amount, currency }, Self::Number(k)) => Ok(Self::Money {
                amount: amount.checked_mul(k).ok_or_else(overflow)?,
                currency,
            }),
            (Self::Number(k), Self::Physical { value, unit })
            | (Self::Physical { value, unit }, Self::Number(k)) => Ok(Self::Physical {
                value: value.checked_mul(k).ok_or_else(overflow)?,
                unit,
            }),
            (Self::Number(k), Self::Count { value, noun })
            | (Self::Count { value, noun }, Self::Number(k)) => Ok(Self::Count {
                value: value.checked_mul(k).ok_or_else(overflow)?,
                noun,
            }),
            (Self::Rate { numerator, per }, Self::Physical { value, unit })
            | (Self::Physical { value, unit }, Self::Rate { numerator, per })
                if unit.rate_denominator() == per =>
            {
                Self::mul(*numerator, Self::Number(value))
            }
            _ => Err("Those values cannot be multiplied together.".to_owned()),
        }
    }

    fn div(lhs: Self, rhs: Self) -> Result<Self, String> {
        let div_err =
            || "That calculation couldn't compute (division by zero or out of range).".to_owned();
        match (lhs, rhs) {
            (Self::Number(a), Self::Number(b)) => {
                Ok(Self::Number(a.checked_div(b).ok_or_else(div_err)?))
            }
            (Self::Number(a), Self::Money { amount: b, .. }) if a.is_zero() => {
                if b.is_zero() {
                    return Err(div_err());
                }
                Ok(Self::Number(Decimal::ZERO))
            }
            (
                Self::Money {
                    amount: a,
                    currency: c1,
                },
                Self::Money {
                    amount: b,
                    currency: c2,
                },
            ) => {
                if c1 != c2 {
                    return Err(format!(
                        "Cannot divide amounts in different currencies ({c1} and {c2})."
                    ));
                }
                Ok(Self::Number(a.checked_div(b).ok_or_else(div_err)?))
            }
            (Self::Money { amount, currency }, Self::Number(k)) => Ok(Self::Money {
                amount: amount.checked_div(k).ok_or_else(div_err)?,
                currency,
            }),
            (Self::Money { amount, currency }, Self::Physical { value, unit })
                if unit.family() == UnitFamily::Duration =>
            {
                Ok(Self::Rate {
                    numerator: Box::new(Self::Money {
                        amount: amount.checked_div(value).ok_or_else(div_err)?,
                        currency,
                    }),
                    per: unit.rate_denominator().to_owned(),
                })
            }
            (Self::Money { amount, currency }, Self::Count { value, noun }) => Ok(Self::Rate {
                numerator: Box::new(Self::Money {
                    amount: amount.checked_div(value).ok_or_else(div_err)?,
                    currency,
                }),
                per: singularize_noun(&noun),
            }),
            (Self::Physical { value: a, unit: u1 }, Self::Physical { value: b, unit: u2 })
                if u1.family() == u2.family() && u1.family() != UnitFamily::Temperature =>
            {
                let b_conv = u2.convert_value(b, u1)?;
                Ok(Self::Number(a.checked_div(b_conv).ok_or_else(div_err)?))
            }
            (Self::Physical { value, unit }, Self::Number(k)) => Ok(Self::Physical {
                value: value.checked_div(k).ok_or_else(div_err)?,
                unit,
            }),
            (Self::Physical { value: a, unit: u1 }, Self::Physical { value: b, unit: u2 })
                if u2.family() == UnitFamily::Duration =>
            {
                Ok(Self::Rate {
                    numerator: Box::new(Self::Physical {
                        value: a.checked_div(b).ok_or_else(div_err)?,
                        unit: u1,
                    }),
                    per: u2.rate_denominator().to_owned(),
                })
            }
            (Self::Count { value: a, noun: n1 }, Self::Count { value: b, noun: n2 })
                if n1.eq_ignore_ascii_case(&n2) =>
            {
                Ok(Self::Number(a.checked_div(b).ok_or_else(div_err)?))
            }
            (Self::Count { value, noun }, Self::Number(k)) => Ok(Self::Count {
                value: value.checked_div(k).ok_or_else(div_err)?,
                noun,
            }),
            (Self::Count { value, noun }, Self::Physical { value: d, unit })
                if unit.family() == UnitFamily::Duration =>
            {
                Ok(Self::Rate {
                    numerator: Box::new(Self::Count {
                        value: value.checked_div(d).ok_or_else(div_err)?,
                        noun,
                    }),
                    per: unit.rate_denominator().to_owned(),
                })
            }
            (
                Self::Rate {
                    numerator: n1,
                    per: p1,
                },
                Self::Rate {
                    numerator: n2,
                    per: p2,
                },
            ) if p1 == p2 => Self::div(*n1, *n2),
            _ => Err("Those values cannot be divided.".to_owned()),
        }
    }

    #[must_use]
    pub fn format_human(&self) -> String {
        match self {
            Self::Number(d) => d.format_human(),
            Self::Percent(d) => format!("{}%", d.format_human()),
            Self::Money { amount, currency } => {
                let exp = u32::from(minor_units(currency));
                let minor = amount.to_minor(exp);
                format_money(&Amount::new(minor, currency, exp), "en")
            }
            Self::Physical { value, unit } => {
                let v = value.format_human();
                match unit {
                    DimUnit::Percent => format!("{v}%"),
                    DimUnit::C => format!("{v} °C"),
                    DimUnit::F => format!("{v} °F"),
                    DimUnit::FlOz => format!("{v} fl oz"),
                    DimUnit::Day => {
                        if v == "1" || v == "-1" {
                            format!("{v} day")
                        } else {
                            format!("{v} days")
                        }
                    }
                    DimUnit::Week => {
                        if v == "1" || v == "-1" {
                            format!("{v} week")
                        } else {
                            format!("{v} weeks")
                        }
                    }
                    other => format!("{v} {}", other.as_str()),
                }
            }
            Self::Count { value, noun } => {
                let shown = value.format_human();
                let noun = centraid_domain::chat::KINDS
                    .iter()
                    .find(|k| shown == "1" && k.plural == noun)
                    .map_or(noun.as_str(), |k| k.name);
                format!("{shown} {noun}")
            }
            Self::Date(d) => format!("{} {}", d.strftime("%A"), spoken_date(*d)),
            Self::WeekdayName { date, weekday } => format!("{weekday} {}", spoken_date(*date)),
            Self::Rate { numerator, per } => format!("{} / {per}", numerator.format_human()),
        }
    }
}

fn shift_date(date: Date, value: Decimal, unit: DimUnit, sign: i64) -> Result<Quantity, String> {
    let raw = value
        .checked_i64_rounded()
        .ok_or_else(|| "Date shift is out of range.".to_owned())?;
    let days = match unit {
        DimUnit::Day => raw.checked_mul(sign),
        DimUnit::Week => raw.checked_mul(7).and_then(|d| d.checked_mul(sign)),
        _ => {
            return Err(
                "I couldn't combine a calendar date with that measurement. Try asking for the lookup on its own."
                    .to_owned(),
            );
        }
    }
    .ok_or_else(|| "Date shift overflowed.".to_owned())?;
    let shifted = date
        .checked_add(days.days())
        .map_err(|_| "Date shift fell outside valid calendar bounds.".to_owned())?;
    Ok(Quantity::Date(shifted))
}

fn singularize_noun(noun: &str) -> String {
    let trimmed = noun.trim();
    if let Some(stem) = trimmed.strip_suffix("ies") {
        format!("{stem}y")
    } else if let Some(stem) = trimmed.strip_suffix('s')
        && !stem.is_empty()
    {
        stem.to_owned()
    } else {
        trimmed.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bill_split_with_tip_and_money_ratio_exact_decimal() {
        let bill = Quantity::Money {
            amount: Decimal::parse("3870").unwrap(),
            currency: "INR".to_owned(),
        };
        let split =
            Quantity::apply_binary(ArithOp::Div, bill, Quantity::Number(Decimal::from_i64(4)))
                .unwrap();
        let with_tip = Quantity::apply_binary(
            ArithOp::Add,
            split,
            Quantity::Percent(Decimal::from_i64(10)),
        )
        .unwrap();
        assert_eq!(with_tip.format_human(), "₹1,064.25");

        let rent = Quantity::Money {
            amount: Decimal::parse("32000").unwrap(),
            currency: "INR".to_owned(),
        };
        let total = Quantity::Money {
            amount: Decimal::parse("50000").unwrap(),
            currency: "INR".to_owned(),
        };
        let ratio = Quantity::apply_binary(ArithOp::Div, rent, total)
            .unwrap()
            .in_unit(DimUnit::Percent)
            .unwrap();
        assert_eq!(ratio.format_human(), "64%");
    }

    #[test]
    fn rejects_mixed_currencies_and_converts_units_and_dates() {
        let inr = Quantity::Money {
            amount: Decimal::from_i64(100),
            currency: "INR".to_owned(),
        };
        let usd = Quantity::Money {
            amount: Decimal::from_i64(100),
            currency: "USD".to_owned(),
        };
        assert!(Quantity::apply_binary(ArithOp::Add, inr.clone(), usd).is_err());

        let rate = Quantity::apply_binary(
            ArithOp::Div,
            Quantity::Money {
                amount: Decimal::from_i64(36_000),
                currency: "INR".to_owned(),
            },
            Quantity::Physical {
                value: Decimal::from_i64(18),
                unit: DimUnit::Day,
            },
        )
        .unwrap();
        assert_eq!(rate.format_human(), "₹2,000.00 / day");

        let km = Quantity::Physical {
            value: Decimal::from_i64(10),
            unit: DimUnit::Km,
        };
        assert_eq!(km.in_unit(DimUnit::Mi).unwrap().format_human(), "6.21 mi");

        let d1 = Date::new(2026, 12, 24).unwrap();
        let d0 = Date::new(2026, 12, 18).unwrap();
        let diff =
            Quantity::apply_binary(ArithOp::Sub, Quantity::Date(d1), Quantity::Date(d0)).unwrap();
        assert_eq!(diff.format_human(), "6 days");

        let shifted = Quantity::apply_binary(
            ArithOp::Add,
            Quantity::Date(d0),
            Quantity::Physical {
                value: Decimal::from_i64(5),
                unit: DimUnit::Day,
            },
        )
        .unwrap();
        assert_eq!(shifted.format_human(), "Wednesday 23 December 2026");
    }
}
