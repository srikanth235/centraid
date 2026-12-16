use std::collections::BTreeMap;

const SCALE: i128 = 1_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Decimal {
    scaled: i128,
}

impl Decimal {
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
        let hundred = Self {
            scaled: 100 * SCALE,
        };
        base.checked_mul(self)?.checked_div(hundred)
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MathOperand {
    pub value: Decimal,
    pub is_percent: bool,
    pub currency: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MathResult {
    pub value: Decimal,
    pub currency: Option<String>,
    pub steps: Vec<String>,
    pub formatted: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Tok {
    Handle(String),
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    LParen,
    RParen,
}

fn tokenize(expr: &str) -> Result<Vec<Tok>, String> {
    let mut out = Vec::new();
    let chars: Vec<char> = expr.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            c if c.is_whitespace() => i += 1,
            '+' => {
                out.push(Tok::Plus);
                i += 1;
            }
            '-' => {
                out.push(Tok::Minus);
                i += 1;
            }
            '*' | '×' => {
                out.push(Tok::Star);
                i += 1;
            }
            '/' | '÷' => {
                out.push(Tok::Slash);
                i += 1;
            }
            '%' => {
                out.push(Tok::Percent);
                i += 1;
            }
            '(' => {
                out.push(Tok::LParen);
                i += 1;
            }
            ')' => {
                out.push(Tok::RParen);
                i += 1;
            }
            '@' => {
                let start = i;
                i += 1;
                while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                    i += 1;
                }
                let handle: String = chars[start..i].iter().collect();
                if handle.len() < 3 {
                    return Err(format!("Invalid math handle `{handle}`"));
                }
                out.push(Tok::Handle(handle));
            }
            other => {
                return Err(format!(
                    "Unexpected token `{other}` in math expression; only grounded handles and + - * / % are allowed"
                ));
            }
        }
    }
    if out.is_empty() {
        return Err("Empty math expression".to_owned());
    }
    Ok(out)
}

#[derive(Debug, Clone)]
struct EvalVal {
    val: Decimal,
    is_percent: bool,
    currency: Option<String>,
}

struct Parser<'a> {
    toks: &'a [Tok],
    pos: usize,
    env: &'a BTreeMap<String, MathOperand>,
    steps: Vec<String>,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }

    fn next(&mut self) -> Option<&Tok> {
        let t = self.toks.get(self.pos);
        if t.is_some() {
            self.pos += 1;
        }
        t
    }

    fn parse_expr(&mut self) -> Result<EvalVal, String> {
        let mut lhs = self.parse_term()?;
        while let Some(op @ (Tok::Plus | Tok::Minus)) = self.peek().cloned() {
            self.next();
            let rhs = self.parse_term()?;
            let currency = lhs.currency.clone().or(rhs.currency.clone());
            let (next_val, step) = if rhs.is_percent {
                let delta = rhs
                    .val
                    .percent_of(lhs.val)
                    .ok_or_else(|| "Math overflow".to_owned())?;
                let res = match op {
                    Tok::Plus => lhs.val.checked_add(delta),
                    Tok::Minus => lhs.val.checked_sub(delta),
                    _ => unreachable!(),
                }
                .ok_or_else(|| "Math overflow".to_owned())?;
                let sym = if matches!(op, Tok::Plus) { "+" } else { "-" };
                (
                    res,
                    format!("{sym}{}% = {}", rhs.val.format_human(), res.format_human()),
                )
            } else {
                let res = match op {
                    Tok::Plus => lhs.val.checked_add(rhs.val),
                    Tok::Minus => lhs.val.checked_sub(rhs.val),
                    _ => unreachable!(),
                }
                .ok_or_else(|| "Math overflow".to_owned())?;
                let sym = if matches!(op, Tok::Plus) { "+" } else { "−" };
                (
                    res,
                    format!(
                        "{} {sym} {} = {}",
                        lhs.val.format_human(),
                        rhs.val.format_human(),
                        res.format_human()
                    ),
                )
            };
            self.steps.push(step);
            lhs = EvalVal {
                val: next_val,
                is_percent: false,
                currency,
            };
        }
        Ok(lhs)
    }

    fn parse_term(&mut self) -> Result<EvalVal, String> {
        let mut lhs = self.parse_factor()?;
        while let Some(op @ (Tok::Star | Tok::Slash)) = self.peek().cloned() {
            self.next();
            let rhs = self.parse_factor()?;
            let currency = lhs.currency.clone().or(rhs.currency.clone());
            let (res, step) = match op {
                Tok::Star => {
                    let res = if lhs.is_percent && !rhs.is_percent {
                        lhs.val.percent_of(rhs.val)
                    } else if rhs.is_percent && !lhs.is_percent {
                        rhs.val.percent_of(lhs.val)
                    } else {
                        lhs.val.checked_mul(rhs.val)
                    }
                    .ok_or_else(|| "Math overflow".to_owned())?;
                    let l_fmt = if lhs.is_percent {
                        format!("{}%", lhs.val.format_human())
                    } else {
                        lhs.val.format_human()
                    };
                    let r_fmt = if rhs.is_percent {
                        format!("{}%", rhs.val.format_human())
                    } else {
                        rhs.val.format_human()
                    };
                    (res, format!("{l_fmt} × {r_fmt} = {}", res.format_human()))
                }
                Tok::Slash => {
                    let res = lhs
                        .val
                        .checked_div(rhs.val)
                        .ok_or_else(|| "Cannot divide by zero.".to_owned())?;
                    (
                        res,
                        format!(
                            "{} ÷ {} = {}",
                            lhs.val.format_human(),
                            rhs.val.format_human(),
                            res.format_human()
                        ),
                    )
                }
                _ => unreachable!(),
            };
            self.steps.push(step);
            lhs = EvalVal {
                val: res,
                is_percent: false,
                currency,
            };
        }
        Ok(lhs)
    }

    fn parse_factor(&mut self) -> Result<EvalVal, String> {
        let mut val = match self.next().cloned() {
            Some(Tok::Handle(h)) => {
                let op = self
                    .env
                    .get(&h)
                    .ok_or_else(|| format!("Unknown grounded value `{h}`"))?;
                EvalVal {
                    val: op.value,
                    is_percent: op.is_percent,
                    currency: op.currency.clone(),
                }
            }
            Some(Tok::LParen) => {
                let inner = self.parse_expr()?;
                if !matches!(self.next(), Some(Tok::RParen)) {
                    return Err("Unclosed parenthesis in math expression".to_owned());
                }
                inner
            }
            Some(Tok::Minus) => {
                let inner = self.parse_factor()?;
                EvalVal {
                    val: Decimal {
                        scaled: -inner.val.scaled,
                    },
                    is_percent: inner.is_percent,
                    currency: inner.currency,
                }
            }
            _ => return Err("Expected a grounded number in math expression".to_owned()),
        };
        if matches!(self.peek(), Some(Tok::Percent)) {
            self.next();
            val.is_percent = true;
        }
        Ok(val)
    }
}

pub fn eval_math(expr: &str, env: &BTreeMap<String, MathOperand>) -> Result<MathResult, String> {
    let toks = tokenize(expr)?;
    let mut parser = Parser {
        toks: &toks,
        pos: 0,
        env,
        steps: Vec::new(),
    };
    let final_val = parser.parse_expr()?;
    if parser.pos != toks.len() {
        return Err("Unexpected trailing tokens in math expression".to_owned());
    }
    let answer = match &final_val.currency {
        Some(cur) if cur == "INR" => format!("₹{}", final_val.val.format_human()),
        Some(cur) if cur == "USD" => format!("${}", final_val.val.format_human()),
        Some(cur) if cur == "EUR" => format!("€{}", final_val.val.format_human()),
        Some(cur) if cur == "GBP" => format!("£{}", final_val.val.format_human()),
        Some(cur) => format!("{} {cur}", final_val.val.format_human()),
        None => final_val.val.format_human(),
    };
    let formatted = if parser.steps.is_empty() {
        answer.clone()
    } else {
        format!("{answer} ({})", parser.steps.join("; "))
    };
    Ok(MathResult {
        value: final_val.val,
        currency: final_val.currency,
        steps: parser.steps,
        formatted,
    })
}

pub fn handles_in_math_expr(expr: &str) -> Result<Vec<String>, String> {
    let toks = tokenize(expr)?;
    Ok(toks
        .into_iter()
        .filter_map(|t| match t {
            Tok::Handle(h) => Some(h),
            _ => None,
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bill_split_with_tip_exact_decimal() {
        let env = BTreeMap::from([
            (
                "@n1".to_owned(),
                MathOperand {
                    value: Decimal::parse("3870").unwrap(),
                    is_percent: false,
                    currency: Some("INR".to_owned()),
                },
            ),
            (
                "@n2".to_owned(),
                MathOperand {
                    value: Decimal::parse("4").unwrap(),
                    is_percent: false,
                    currency: None,
                },
            ),
            (
                "@n3".to_owned(),
                MathOperand {
                    value: Decimal::parse("10").unwrap(),
                    is_percent: true,
                    currency: None,
                },
            ),
        ]);
        let res = eval_math("(@n1 / @n2) + @n3", &env).unwrap();
        assert_eq!(res.value, Decimal::parse("1064.25").unwrap());
        assert_eq!(
            res.formatted,
            "₹1,064.25 (3,870 ÷ 4 = 967.50; +10% = 1,064.25)"
        );
    }

    #[test]
    fn rejects_ungrounded_raw_numbers() {
        let env = BTreeMap::new();
        assert!(eval_math("3870 / 4", &env).is_err());
    }
}
