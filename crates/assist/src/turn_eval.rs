use jiff::tz::TimeZone;
use jiff::{Timestamp, Zoned};

use crate::ast::{
    ArithOp, BoolExpr, CmpOp, DoValue, EvalExpr, PredValue, SelectStmt, Statement, TableSelect,
};
use crate::exec::ReadPlan;
use crate::lex::LexedTurn;
use crate::math::{Decimal, DimUnit, Quantity};
use crate::temporal::{EvaluatedTemporal, HolidayKind, TemporalSpec};
use crate::turn_render::plain_date_label;

pub(crate) fn temporal_start_str(eval: &EvaluatedTemporal) -> &str {
    match eval {
        EvaluatedTemporal::Instant(s)
        | EvaluatedTemporal::Date(s)
        | EvaluatedTemporal::BeforeDate(s) => s.as_str(),
        EvaluatedTemporal::DateRange { start, .. }
        | EvaluatedTemporal::DateTimeRange { start, .. } => start.as_str(),
    }
}

pub(crate) fn eval_temporal_spec_zoned(
    spec: &TemporalSpec,
    now: &Zoned,
) -> Result<EvaluatedTemporal, String> {
    spec.eval_zoned(now, None).map_err(|e| e.to_string())
}

pub(crate) fn eval_temporal_spec_zoned_future(
    spec: &TemporalSpec,
    now: &Zoned,
) -> Result<EvaluatedTemporal, String> {
    spec.eval_zoned_future(now, None).map_err(|e| e.to_string())
}

pub(crate) fn eval_temporal_zoned(raw: &str, now: &Zoned) -> Result<EvaluatedTemporal, String> {
    let spec = TemporalSpec::parse(raw).map_err(|e| e.to_string())?;
    eval_temporal_spec_zoned(&spec, now)
}

pub(crate) fn eval_temporal_filter(raw: &str, now: &Zoned) -> Result<(String, String), String> {
    let evaluated = eval_temporal_zoned(raw, now)?;
    let label = plain_date_label(raw, &evaluated, now.date());
    let value = match evaluated {
        EvaluatedTemporal::Instant(iso)
        | EvaluatedTemporal::Date(iso)
        | EvaluatedTemporal::BeforeDate(iso) => iso,
        EvaluatedTemporal::DateRange { start, end }
        | EvaluatedTemporal::DateTimeRange { start, end } => format!("{start}..{end}"),
    };
    Ok((value, label))
}

pub(crate) fn check_number_provenance(stmt: &Statement, lexed: &LexedTurn) -> Option<String> {
    let mut bad = Vec::new();
    match stmt {
        Statement::Select(SelectStmt::FreeAt(_) | SelectStmt::ClashesAt(_)) => {}
        Statement::Select(SelectStmt::Table(t)) => {
            collect_unproven_table_numbers(t, lexed, &mut bad);
        }
        Statement::Eval(prog) => {
            for binding in &prog.bindings {
                collect_unproven_table_numbers(binding, lexed, &mut bad);
            }
            collect_unproven_eval_expr(&prog.expr, lexed, &mut bad);
        }
        Statement::Do(steps) => {
            for s in steps {
                for (field, val) in &s.args {
                    if let DoValue::Splits(parts) = val {
                        bad.extend(
                            parts
                                .iter()
                                .filter(|p| !lexed.allows_number("amount", &p.amount))
                                .map(|p| p.amount.clone()),
                        );
                    }
                    if let DoValue::Number(n) = val
                        && !lexed.allows_number(field, n)
                    {
                        bad.push(n.clone());
                    }
                }
            }
        }
        _ => {}
    }
    if bad.is_empty() {
        None
    } else {
        Some("I wasn't sure which item or amount you meant. Could you rephrase?".to_owned())
    }
}

pub(crate) fn collect_unproven_table_numbers(
    t: &TableSelect,
    lexed: &LexedTurn,
    bad: &mut Vec<String>,
) {
    if let Some(lim) = t.limit {
        let s = lim.to_string();
        if !matches!(s.as_str(), "1" | "3" | "5" | "10") && !lexed.contains_number(&s) {
            bad.push(s);
        }
    }
    if let Some(filter) = &t.filter {
        collect_unproven_filter_numbers(filter, lexed, bad);
    }
}

pub(crate) fn collect_unproven_filter_numbers(
    expr: &BoolExpr,
    lexed: &LexedTurn,
    bad: &mut Vec<String>,
) {
    match expr {
        BoolExpr::And(l, r) | BoolExpr::Or(l, r) => {
            collect_unproven_filter_numbers(l, lexed, bad);
            collect_unproven_filter_numbers(r, lexed, bad);
        }
        BoolExpr::Not(inner) => collect_unproven_filter_numbers(inner, lexed, bad),
        BoolExpr::Cmp {
            column,
            op,
            value: PredValue::Number(n),
        } => {
            let sign_boundary = matches!(column.as_str(), "remaining" | "balance")
                && n == "0"
                && matches!(op, CmpOp::Lt | CmpOp::Le | CmpOp::Gt | CmpOp::Ge);
            if !sign_boundary && !lexed.allows_number(column, n) {
                bad.push(n.clone());
            }
        }
        _ => {}
    }
}

pub(crate) fn collect_unproven_eval_expr(
    expr: &EvalExpr,
    lexed: &LexedTurn,
    bad: &mut Vec<String>,
) {
    match expr {
        EvalExpr::Reg(_)
        | EvalExpr::Prev
        | EvalExpr::Today
        | EvalExpr::DateOf(_)
        | EvalExpr::DaysIn(_) => {}
        EvalExpr::Number(n) | EvalExpr::Percent(n) | EvalExpr::WithUnit { value: n, .. } => {
            if n != "100" && !lexed.contains_number(n) {
                bad.push(n.clone());
            }
        }
        EvalExpr::Weekday(inner)
        | EvalExpr::Sqrt(inner)
        | EvalExpr::Neg(inner)
        | EvalExpr::InUnit { expr: inner, .. } => {
            collect_unproven_eval_expr(inner, lexed, bad);
        }
        EvalExpr::Binary { left, right, .. } => {
            collect_unproven_eval_expr(left, lexed, bad);
            collect_unproven_eval_expr(right, lexed, bad);
        }
    }
}

pub(crate) fn eval_expr_needs_scalar_guard(_expr: &EvalExpr) -> bool {
    true
}

pub(crate) fn eval_expr_is_date_math(expr: &EvalExpr) -> bool {
    match expr {
        EvalExpr::Today | EvalExpr::DateOf(_) | EvalExpr::Weekday(_) => true,
        EvalExpr::Reg(_)
        | EvalExpr::Prev
        | EvalExpr::Number(_)
        | EvalExpr::Percent(_)
        | EvalExpr::WithUnit { .. }
        | EvalExpr::DaysIn(_) => false,
        EvalExpr::Sqrt(inner) | EvalExpr::Neg(inner) | EvalExpr::InUnit { expr: inner, .. } => {
            eval_expr_is_date_math(inner)
        }
        EvalExpr::Binary { left, right, .. } => {
            eval_expr_is_date_math(left) || eval_expr_is_date_math(right)
        }
    }
}

pub(crate) fn parse_prev_scalar(raw: &str) -> Option<Quantity> {
    let trimmed = raw
        .trim()
        .trim_start_matches(['₹', '$', '€', '£', '¥'])
        .trim();
    if trimmed.is_empty() {
        return None;
    }
    let head = trimmed.split_whitespace().next()?;
    let cleaned = head
        .trim_end_matches(['%', ',', '.', ';', ')'])
        .replace(',', "");
    if cleaned.contains(':') || cleaned.len() >= 2 && cleaned[1..].contains('-') {
        return None;
    }
    Decimal::parse(&cleaned).map(Quantity::Number)
}

#[cfg(test)]
pub(crate) fn eval_eval_expr(
    expr: &EvalExpr,
    regs: &[Quantity],
    now: &Zoned,
    roll_future_month_day: bool,
) -> Result<Quantity, String> {
    eval_eval_expr_with_prev(expr, regs, None, now, roll_future_month_day)
}

pub(crate) fn eval_eval_expr_with_prev(
    expr: &EvalExpr,
    regs: &[Quantity],
    prev_val: Option<&Quantity>,
    now: &Zoned,
    roll_future_month_day: bool,
) -> Result<Quantity, String> {
    match expr {
        EvalExpr::Reg(idx) => regs
            .get(usize::from(idx.saturating_sub(1)))
            .cloned()
            .ok_or_else(|| format!("Missing binding ${idx}.")),
        EvalExpr::Prev => prev_val
            .cloned()
            .ok_or_else(|| "Missing previous value $prev.".to_owned()),
        EvalExpr::Number(raw) => Decimal::parse(raw)
            .map(Quantity::Number)
            .ok_or_else(|| format!("I couldn't read `{raw}` as a number.")),
        EvalExpr::Percent(raw) => Decimal::parse(raw)
            .map(Quantity::Percent)
            .ok_or_else(|| format!("I couldn't read `{raw}` as a percentage.")),
        EvalExpr::WithUnit { value, unit } => Decimal::parse(value)
            .map(|v| Quantity::Physical {
                value: v,
                unit: *unit,
            })
            .ok_or_else(|| format!("I couldn't read `{value}` as a number.")),
        EvalExpr::Today => Ok(Quantity::Date(now.date())),
        EvalExpr::DateOf(raw) => {
            let eval = eval_temporal_zoned(raw, now)?;
            let raw_iso = temporal_start_str(&eval);
            let short = raw_iso.get(..10).unwrap_or(raw_iso);
            let mut target = short
                .parse::<jiff::civil::Date>()
                .map_err(|_| format!("I couldn't read `{raw}` as a calendar date."))?;
            let has_year = raw
                .split(|c: char| !c.is_ascii_digit())
                .any(|w| w.len() == 4);
            let is_new_year = matches!(
                TemporalSpec::parse(raw),
                Ok(TemporalSpec::Holiday {
                    kind: HolidayKind::NewYear,
                    year: None,
                    ..
                })
            );
            if !has_year
                && target < now.date()
                && (roll_future_month_day || is_new_year)
                && let Ok(next_y) =
                    jiff::civil::Date::new(target.year() + 1, target.month(), target.day())
            {
                target = next_y;
            }
            Ok(Quantity::Date(target))
        }
        EvalExpr::DaysIn(raw) => {
            let eval = eval_temporal_zoned(raw, now)?;
            let days = match &eval {
                EvaluatedTemporal::DateRange { start, end }
                | EvaluatedTemporal::DateTimeRange { start, end } => {
                    let s = start
                        .get(..10)
                        .and_then(|d| d.parse::<jiff::civil::Date>().ok())
                        .ok_or_else(|| format!("I couldn't read range start `{start}`."))?;
                    let mut e = end
                        .get(..10)
                        .and_then(|d| d.parse::<jiff::civil::Date>().ok())
                        .ok_or_else(|| format!("I couldn't read range end `{end}`."))?;
                    if s <= now.date() && e > now.date() {
                        e = now.date();
                    }
                    i64::from(s.until(e).map(|sp| sp.get_days()).unwrap_or(0))
                        .saturating_add(1)
                        .max(1)
                }
                EvaluatedTemporal::Date(_)
                | EvaluatedTemporal::Instant(_)
                | EvaluatedTemporal::BeforeDate(_) => 1,
            };
            Ok(Quantity::Physical {
                value: Decimal::from_i64(days),
                unit: DimUnit::Day,
            })
        }
        EvalExpr::Weekday(inner) => {
            eval_eval_expr_with_prev(inner, regs, prev_val, now, roll_future_month_day)?.weekday()
        }
        EvalExpr::Sqrt(inner) => {
            eval_eval_expr_with_prev(inner, regs, prev_val, now, roll_future_month_day)?.sqrt()
        }
        EvalExpr::Neg(inner) => {
            eval_eval_expr_with_prev(inner, regs, prev_val, now, roll_future_month_day)?.negate()
        }
        EvalExpr::InUnit { expr: inner, unit } => {
            eval_eval_expr_with_prev(inner, regs, prev_val, now, roll_future_month_day)?
                .in_unit(*unit)
        }
        EvalExpr::Binary { op, left, right } => {
            if *op == ArithOp::Sub && is_calendar_point(left) && is_calendar_point(right) {
                return days_between(left, right, regs, prev_val, now);
            }
            let roll_left = roll_future_month_day
                || (*op == ArithOp::Sub && matches!(right.as_ref(), EvalExpr::Today));
            let lhs = eval_eval_expr_with_prev(left, regs, prev_val, now, roll_left)?;
            let rhs = eval_eval_expr_with_prev(right, regs, prev_val, now, false)?;
            Quantity::apply_binary(*op, lhs, rhs)
        }
    }
}

fn is_calendar_point(expr: &EvalExpr) -> bool {
    matches!(expr, EvalExpr::Today | EvalExpr::DateOf(_))
}

fn days_between(
    end: &EvalExpr,
    start: &EvalExpr,
    regs: &[Quantity],
    prev_val: Option<&Quantity>,
    now: &Zoned,
) -> Result<Quantity, String> {
    let mut to = eval_eval_expr_with_prev(end, regs, prev_val, now, false)?;
    let mut from = eval_eval_expr_with_prev(start, regs, prev_val, now, false)?;
    if let (Quantity::Date(to_day), Quantity::Date(from_day)) = (&mut to, &mut from) {
        if matches!(end, EvalExpr::Today) {
            if *from_day > *to_day && recurs_yearly(start) {
                *from_day = shift_date(*from_day, jiff::Span::new().years(-1))?;
            }
        } else if *to_day < *from_day {
            if recurs_yearly(end) {
                *to_day = shift_date(*to_day, jiff::Span::new().years(1))?;
            } else if is_bare_weekday_point(end) {
                *to_day = shift_date(*to_day, jiff::Span::new().days(7))?;
            }
        }
    }
    Quantity::apply_binary(ArithOp::Sub, to, from)
}

fn recurs_yearly(expr: &EvalExpr) -> bool {
    matches!(
        expr,
        EvalExpr::DateOf(raw) if matches!(
            TemporalSpec::parse(raw),
            Ok(TemporalSpec::MonthDay { year: None, .. }
                | TemporalSpec::Holiday { year: None, .. })
        )
    )
}

fn is_bare_weekday_point(expr: &EvalExpr) -> bool {
    matches!(
        expr,
        EvalExpr::DateOf(raw) if matches!(
            TemporalSpec::parse(raw),
            Ok(TemporalSpec::Weekday { shift: None, part: None, .. })
        )
    )
}

fn shift_date(date: jiff::civil::Date, span: jiff::Span) -> Result<jiff::civil::Date, String> {
    date.checked_add(span)
        .map_err(|_| "That date is out of range.".to_owned())
}

pub(crate) fn zero_quantity_like(first: &Quantity, query: &ReadPlan) -> Quantity {
    match first {
        Quantity::Money { currency, .. } if query.kind == "transaction" => Quantity::Money {
            amount: Decimal::ZERO,
            currency: currency.clone(),
        },
        Quantity::Physical { unit, .. } => Quantity::Physical {
            value: Decimal::ZERO,
            unit: *unit,
        },
        Quantity::Count { noun, .. } => Quantity::Count {
            value: Decimal::ZERO,
            noun: noun.clone(),
        },
        _ => Quantity::Number(Decimal::ZERO),
    }
}

pub(crate) fn resolve_now(now_iso: Option<&str>, tz: &str) -> Zoned {
    let zone = if tz.is_empty() {
        TimeZone::UTC
    } else {
        TimeZone::get(tz).unwrap_or(TimeZone::UTC)
    };
    if let Some(raw) = now_iso {
        if let Ok(ts) = raw.parse::<Timestamp>() {
            return ts.to_zoned(zone);
        }
        if let Ok(dt) = raw.parse::<jiff::civil::DateTime>()
            && let Ok(z) = zone.to_zoned(dt)
        {
            return z;
        }
    }
    Timestamp::now().to_zoned(zone)
}
