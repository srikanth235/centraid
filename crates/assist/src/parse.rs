use centraid_domain::chat::FilterOps;
use centraid_domain::chat_dialect::{EVAL_KW, SELECT_KW};
use thiserror::Error;

use crate::ast::{
    AggFunc, ArithOp, BoolExpr, CmpOp, DoStep, DoValue, EvalExpr, EvalProgram, OrderSpec,
    PredValue, RefTarget, SelectItem, SelectStmt, SortDir, Statement, TableSelect,
};
use crate::math::DimUnit;
use crate::schema::{AssistSchema, ColType, supports_bulk_subquery};
use crate::temporal::{IntervalSpec, TemporalSpec};

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ParseError {
    #[error("unexpected end of input")]
    Eof,
    #[error("unexpected token `{found}` at byte {pos}, expected {expected}")]
    Unexpected {
        pos: usize,
        found: String,
        expected: String,
    },
    #[error("schema error: {0}")]
    Schema(String),
}

pub(crate) fn calculation(text: &str) -> Option<EvalExpr> {
    if text.len() > 96 {
        return None;
    }
    let lower = text.trim().to_ascii_lowercase();
    let question = lower.strip_suffix('?').unwrap_or(&lower).trim();

    if let Some(conv) = parse_direct_unit_conversion(question) {
        return Some(conv);
    }
    if let Some(date_math) = parse_direct_date_math(question) {
        return Some(date_math);
    }
    if let Some(root) = parse_direct_sqrt(question) {
        return Some(root);
    }
    if let Some(split) = parse_direct_split(question) {
        return Some(split);
    }

    let body = ["what is ", "what's ", "calculate "]
        .iter()
        .find_map(|prefix| question.strip_prefix(prefix))
        .unwrap_or(question);
    let expression = body.replace('×', "*").replace('÷', "/").replace('−', "-");
    let parse_pure = |input: &str| {
        if !input
            .bytes()
            .all(|b| b.is_ascii_digit() || b" .+-*/()".contains(&b))
        {
            return None;
        }
        for number in input.split(|c: char| !c.is_ascii_digit() && c != '.') {
            if number.len() > 16
                || number
                    .split_once('.')
                    .is_some_and(|(_, f)| f.len() > 6 || f.is_empty())
            {
                return None;
            }
        }
        let mut parser = Parser::new(input);
        let expr = parser.parse_eval_add().ok()?;
        parser.skip_ws();
        parser.is_eof().then_some(expr)
    };
    if let Some((part, whole)) = expression
        .split_once("% of ")
        .or_else(|| expression.split_once(" percent of "))
    {
        let (EvalExpr::Number(p), EvalExpr::Number(w)) = (parse_pure(part)?, parse_pure(whole)?)
        else {
            return None;
        };
        return Some(EvalExpr::Binary {
            op: ArithOp::Mul,
            left: Box::new(EvalExpr::Percent(p)),
            right: Box::new(EvalExpr::Number(w)),
        });
    }
    if let Some((part_raw, whole_raw)) = ["what percent is ", "what percentage is ", "what % is "]
        .iter()
        .find_map(|p| question.strip_prefix(p))
        .and_then(|rest| rest.split_once(" of "))
        .or_else(|| {
            question
                .split_once(" is what percent of ")
                .or_else(|| question.split_once(" is what percentage of "))
                .or_else(|| question.split_once(" is what % of "))
        })
    {
        let part = parse_clean_calc_number(part_raw)?;
        let whole = parse_clean_calc_number(whole_raw)?;
        if whole.parse::<f64>().ok().is_some_and(|w| w != 0.0) {
            return Some(EvalExpr::InUnit {
                expr: Box::new(EvalExpr::Binary {
                    op: ArithOp::Div,
                    left: Box::new(EvalExpr::Number(part)),
                    right: Box::new(EvalExpr::Number(whole)),
                }),
                unit: DimUnit::Percent,
            });
        }
    }
    if !body.contains(['÷', '−'])
        && !expression.contains(['+', '*'])
        && !expression.contains(" - ")
        && !expression.contains(" / ")
        && !question.starts_with("calculate ")
    {
        return None;
    }
    let expr = parse_pure(&expression)?;
    matches!(expr, EvalExpr::Binary { .. }).then_some(expr)
}

fn parse_clean_calc_number(raw: &str) -> Option<String> {
    let trimmed = raw
        .trim()
        .trim_start_matches(['$', '₹', '€', '£'])
        .replace(',', "");
    let s = trimmed
        .strip_suffix(" rupees")
        .or_else(|| trimmed.strip_suffix(" rupee"))
        .or_else(|| trimmed.strip_suffix(" dollars"))
        .or_else(|| trimmed.strip_suffix(" dollar"))
        .unwrap_or(&trimmed)
        .trim();
    if s.is_empty() || s.len() > 16 || !s.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return None;
    }
    if s.starts_with('.')
        || s.split('.').count() > 2
        || s.split_once('.')
            .is_some_and(|(_, f)| f.len() > 6 || f.is_empty())
    {
        return None;
    }
    Some(s.to_owned())
}

fn parse_direct_sqrt(question: &str) -> Option<EvalExpr> {
    let body = ["what is ", "what's ", "calculate ", "find "]
        .iter()
        .find_map(|prefix| question.strip_prefix(prefix))
        .unwrap_or(question)
        .trim();
    let body = body.strip_prefix("the ").unwrap_or(body).trim();
    let num_raw = ["square root of ", "sqrt of ", "sqrt(", "sqrt "]
        .iter()
        .find_map(|prefix| body.strip_prefix(prefix))?
        .trim_end_matches(')')
        .trim();
    let num = parse_clean_calc_number(num_raw)?;
    Some(EvalExpr::Sqrt(Box::new(EvalExpr::Number(num))))
}

fn parse_direct_split(question: &str) -> Option<EvalExpr> {
    let body = ["calculate ", "what is ", "what's "]
        .iter()
        .find_map(|prefix| question.strip_prefix(prefix))
        .unwrap_or(question)
        .trim();
    if let Some(rest) = body.strip_prefix("split ") {
        let (lhs_raw, rhs_raw) = rest
            .split_once(" between ")
            .or_else(|| rest.split_once(" among "))
            .or_else(|| rest.split_once(" into "))
            .or_else(|| rest.split_once(" by "))?;
        let lhs = parse_clean_calc_number(lhs_raw)?;
        let rhs_clean = rhs_raw
            .trim()
            .trim_end_matches(" people")
            .trim_end_matches(" ways")
            .trim_end_matches(" parts")
            .trim_end_matches(" persons")
            .trim();
        let rhs = parse_clean_calc_number(rhs_clean)?;
        return Some(EvalExpr::Binary {
            op: ArithOp::Div,
            left: Box::new(EvalExpr::Number(lhs)),
            right: Box::new(EvalExpr::Number(rhs)),
        });
    }
    if let Some(rest) = body.strip_prefix("divide ")
        && let Some((lhs_raw, rhs_raw)) = rest.split_once(" by ")
    {
        let lhs = parse_clean_calc_number(lhs_raw)?;
        let rhs = parse_clean_calc_number(rhs_raw)?;
        return Some(EvalExpr::Binary {
            op: ArithOp::Div,
            left: Box::new(EvalExpr::Number(lhs)),
            right: Box::new(EvalExpr::Number(rhs)),
        });
    }
    None
}

fn parse_unit_quantity(raw: &str) -> Option<(String, DimUnit)> {
    let lhs = raw.trim();
    let mut num_end = 0usize;
    for (idx, ch) in lhs.char_indices() {
        if ch.is_ascii_digit() || ch == '.' || (idx == 0 && ch == '-') {
            num_end = idx + ch.len_utf8();
        } else {
            break;
        }
    }
    if num_end == 0 || num_end > 16 {
        return None;
    }
    let num_str = &lhs[..num_end];
    if num_str
        .split_once('.')
        .is_some_and(|(_, f)| f.len() > 6 || f.is_empty())
    {
        return None;
    }
    let from_raw = lhs[num_end..].trim();
    let from_unit = DimUnit::parse(from_raw)?;
    if from_unit == DimUnit::Percent {
        return None;
    }
    Some((num_str.to_owned(), from_unit))
}

fn parse_direct_unit_conversion(question: &str) -> Option<EvalExpr> {
    if let Some(rest) = question.strip_prefix("how many ")
        && let Some((to_raw, rhs_raw)) = rest
            .split_once(" are there in ")
            .or_else(|| rest.split_once(" are in "))
            .or_else(|| rest.split_once(" is in "))
            .or_else(|| rest.split_once(" equals "))
            .or_else(|| rest.split_once(" equal "))
            .or_else(|| rest.split_once(" is "))
            .or_else(|| rest.split_once(" are "))
            .or_else(|| rest.split_once(" in "))
        && let Some(to_unit) = DimUnit::parse(to_raw.trim())
        && to_unit != DimUnit::Percent
        && let Some((num_str, from_unit)) = parse_unit_quantity(rhs_raw)
    {
        return Some(EvalExpr::InUnit {
            expr: Box::new(EvalExpr::WithUnit {
                value: num_str,
                unit: from_unit,
            }),
            unit: to_unit,
        });
    }
    let body = ["convert ", "what is ", "what's ", "how much is "]
        .iter()
        .find_map(|prefix| question.strip_prefix(prefix))
        .unwrap_or(question)
        .trim();
    let (lhs, rhs_raw) = body
        .split_once(" to ")
        .or_else(|| body.split_once(" into "))
        .or_else(|| body.split_once(" in "))?;
    let to_unit = DimUnit::parse(rhs_raw.trim())?;
    if to_unit == DimUnit::Percent {
        return None;
    }
    let (num_str, from_unit) = parse_unit_quantity(lhs)?;
    Some(EvalExpr::InUnit {
        expr: Box::new(EvalExpr::WithUnit {
            value: num_str,
            unit: from_unit,
        }),
        unit: to_unit,
    })
}

fn strip_ordinal_day(tok: &str) -> Option<&str> {
    let trimmed = tok
        .strip_suffix("st")
        .or_else(|| tok.strip_suffix("nd"))
        .or_else(|| tok.strip_suffix("rd"))
        .or_else(|| tok.strip_suffix("th"))
        .unwrap_or(tok);
    (!trimmed.is_empty()
        && trimmed.len() <= 2
        && trimmed.bytes().all(|b| b.is_ascii_digit())
        && trimmed.parse::<u8>().is_ok_and(|d| (1..=31).contains(&d)))
    .then_some(trimmed)
}

fn normalize_calc_temporal(raw: &str) -> Option<String> {
    let cleaned = raw
        .trim()
        .replace(['\'', '’'], "")
        .replace(" the ", " ")
        .replace(" of ", " ")
        .trim()
        .to_owned();
    let stripped = cleaned
        .strip_prefix("the ")
        .unwrap_or(&cleaned)
        .trim()
        .to_owned();
    let normalized = match stripped.as_str() {
        "new years day" | "new year day" | "new year" => "new year".to_owned(),
        "new years eve" | "new year eve" => "new years eve".to_owned(),
        "christmas day" => "christmas".to_owned(),
        "valentines" | "valentine day" => "valentines day".to_owned(),
        other => {
            let parts: Vec<&str> = other.split_whitespace().collect();
            match parts.as_slice() {
                [day_raw, month]
                    if crate::temporal::parse_month_name(month).is_some()
                        && strip_ordinal_day(day_raw).is_some() =>
                {
                    format!("{month} {}", strip_ordinal_day(day_raw).unwrap())
                }
                [day_raw, month, year]
                    if crate::temporal::parse_month_name(month).is_some()
                        && strip_ordinal_day(day_raw).is_some()
                        && year.len() == 4
                        && year.bytes().all(|b| b.is_ascii_digit()) =>
                {
                    format!("{month} {} {year}", strip_ordinal_day(day_raw).unwrap())
                }
                [month, day_raw]
                    if crate::temporal::parse_month_name(month).is_some()
                        && strip_ordinal_day(day_raw).is_some() =>
                {
                    format!("{month} {}", strip_ordinal_day(day_raw).unwrap())
                }
                [month, day_raw, year]
                    if crate::temporal::parse_month_name(month).is_some()
                        && strip_ordinal_day(day_raw).is_some()
                        && year.len() == 4
                        && year.bytes().all(|b| b.is_ascii_digit()) =>
                {
                    format!("{month} {} {year}", strip_ordinal_day(day_raw).unwrap())
                }
                _ => other.to_owned(),
            }
        }
    };
    let spec = TemporalSpec::parse(&normalized).ok()?;
    match spec {
        TemporalSpec::Yesterday
        | TemporalSpec::Tomorrow
        | TemporalSpec::DayBeforeYesterday
        | TemporalSpec::DayAfterTomorrow
        | TemporalSpec::Weekday { part: None, .. }
        | TemporalSpec::ExactDate(_)
        | TemporalSpec::MonthDay { suffix: None, .. }
        | TemporalSpec::DayOfMonth { suffix: None, .. }
        | TemporalSpec::Holiday { suffix: None, .. } => Some(normalized),
        TemporalSpec::Now
        | TemporalSpec::Today
        | TemporalSpec::Tonight
        | TemporalSpec::LastNight
        | TemporalSpec::Overdue
        | TemporalSpec::Focus
        | TemporalSpec::Period { .. }
        | TemporalSpec::Rolling { .. }
        | TemporalSpec::DayNamedWithSuffix { .. }
        | TemporalSpec::Weekday { part: Some(_), .. }
        | TemporalSpec::MonthDay {
            suffix: Some(_), ..
        }
        | TemporalSpec::DayOfMonth {
            suffix: Some(_), ..
        }
        | TemporalSpec::Holiday {
            suffix: Some(_), ..
        }
        | TemporalSpec::ExactDateWithTime(_, _)
        | TemporalSpec::ExactMonth(_, _)
        | TemporalSpec::MonthOnly { .. }
        | TemporalSpec::ExactYear(_)
        | TemporalSpec::TimeOnly(_)
        | TemporalSpec::PartOfDayOnly(_)
        | TemporalSpec::Since(_) => None,
    }
}

fn parse_direct_date_math(question: &str) -> Option<EvalExpr> {
    if let Some(target) = [
        "what day of the week is ",
        "which day of the week is ",
        "what weekday is ",
        "which weekday is ",
        "what day is ",
    ]
    .iter()
    .find_map(|p| question.strip_prefix(p))
    {
        let date_str = normalize_calc_temporal(target)?;
        return Some(EvalExpr::Weekday(Box::new(EvalExpr::DateOf(date_str))));
    }
    let q = ["how many ", "calculate ", "what is ", "what's "]
        .iter()
        .find_map(|p| question.strip_prefix(p))
        .unwrap_or(question)
        .trim();
    let (in_weeks, rest) = q
        .strip_prefix("days ")
        .map(|rest| (false, rest))
        .or_else(|| q.strip_prefix("weeks ").map(|rest| (true, rest)))?;
    let rest = ["are there ", "is it ", "are "]
        .iter()
        .find_map(|filler| rest.strip_prefix(filler))
        .unwrap_or(rest);

    let (end, start) = if let Some(target) = ["until ", "till ", "left until ", "to "]
        .iter()
        .find_map(|p| rest.strip_prefix(p))
    {
        (
            EvalExpr::DateOf(normalize_calc_temporal(target)?),
            EvalExpr::Today,
        )
    } else if let Some(target) = rest.strip_prefix("since ") {
        (
            EvalExpr::Today,
            EvalExpr::DateOf(normalize_calc_temporal(target)?),
        )
    } else {
        let (from, to) = if let Some(span) = rest.strip_prefix("between ") {
            span.split_once(" and ")?
        } else {
            let span = rest.strip_prefix("from ")?;
            [" to ", " until ", " till "]
                .iter()
                .find_map(|joiner| span.split_once(joiner))?
        };
        let (start, end) = (calc_point(from)?, calc_point(to)?);
        if start == end {
            return None;
        }
        (end, start)
    };
    let days = EvalExpr::Binary {
        op: ArithOp::Sub,
        left: Box::new(end),
        right: Box::new(start),
    };
    Some(if in_weeks {
        EvalExpr::InUnit {
            expr: Box::new(days),
            unit: DimUnit::Week,
        }
    } else {
        days
    })
}

fn calc_point(raw: &str) -> Option<EvalExpr> {
    if matches!(raw.trim(), "today" | "now") {
        return Some(EvalExpr::Today);
    }
    normalize_calc_temporal(raw).map(EvalExpr::DateOf)
}

pub fn parse_statement(input: &str) -> Result<Statement, ParseError> {
    let mut p = Parser::new(input);
    let stmt = p.parse_statement()?;
    p.skip_ws();
    if !p.is_eof() {
        return Err(ParseError::Unexpected {
            pos: p.pos,
            found: p.rest().to_owned(),
            expected: "end of statement".to_owned(),
        });
    }
    Ok(stmt)
}

pub fn validate_statement(stmt: &Statement, schema: &AssistSchema) -> Result<(), ParseError> {
    match stmt {
        Statement::Select(SelectStmt::FreeAt(t) | SelectStmt::ClashesAt(t)) => {
            TemporalSpec::parse(t).map_err(|e| ParseError::Schema(e.to_string()))?;
            Ok(())
        }
        Statement::Select(SelectStmt::Table(table_sel)) => validate_table_select(table_sel, schema),
        Statement::Eval(prog) => validate_eval_program(prog, schema),
        Statement::Do(steps) => {
            if steps.is_empty() || steps.len() > 3 {
                return Err(ParseError::Schema(
                    "do() requires between 1 and 3 steps".to_owned(),
                ));
            }
            for (idx, step) in steps.iter().enumerate() {
                validate_do_step(step, idx, schema)?;
            }
            Ok(())
        }
        Statement::Open(id) => {
            if schema.guides.iter().any(|g| g.id == *id) {
                Ok(())
            } else {
                Err(ParseError::Schema(format!("unknown guide `{id}`")))
            }
        }
        Statement::More
        | Statement::Chat
        | Statement::Clarify
        | Statement::Undo
        | Statement::Cancel => Ok(()),
    }
}

fn validate_eval_program(prog: &EvalProgram, schema: &AssistSchema) -> Result<(), ParseError> {
    if prog.bindings.len() > 2 {
        return Err(ParseError::Schema(
            "EVAL supports at most 2 query bindings ($1, $2)".to_owned(),
        ));
    }
    for (idx, sel) in prog.bindings.iter().enumerate() {
        validate_table_select(sel, schema)?;
        if sel.group_by.is_some() {
            return Err(ParseError::Schema(format!(
                "${} binding cannot use GROUP BY",
                idx + 1
            )));
        }
        if sel.columns.len() != 1 {
            return Err(ParseError::Schema(format!(
                "${} binding must select a single scalar value",
                idx + 1
            )));
        }
        match &sel.columns[0] {
            SelectItem::CountStar => {}
            SelectItem::Agg { column, .. } => {
                if !schema
                    .table(&sel.table)
                    .and_then(|table| table.column(column))
                    .is_some_and(|c| c.bind_reduction)
                {
                    return Err(ParseError::Schema(format!(
                        "unsupported aggregate binding on `{}.{column}`",
                        sel.table
                    )));
                }
            }
            SelectItem::Column(col) => {
                let table = schema
                    .table(&sel.table)
                    .ok_or_else(|| ParseError::Schema(format!("unknown table `{}`", sel.table)))?;
                let cdef = table
                    .columns
                    .iter()
                    .find(|c| c.name == *col)
                    .ok_or_else(|| {
                        ParseError::Schema(format!("unknown column `{col}` on `{}`", table.name))
                    })?;
                if !cdef.scalar {
                    return Err(ParseError::Schema(format!(
                        "column `{col}` on `{}` is not a scalar quantity or date",
                        table.name
                    )));
                }
            }
            SelectItem::Wildcard => {
                return Err(ParseError::Schema(format!(
                    "${} binding cannot use {SELECT_KW} *",
                    idx + 1
                )));
            }
        }
    }
    let max_reg = u8::try_from(prog.bindings.len()).unwrap_or(0);
    if max_reg == 0
        && matches!(
            &prog.expr,
            EvalExpr::Number(_) | EvalExpr::Percent(_) | EvalExpr::WithUnit { .. }
        )
    {
        return Err(ParseError::Schema(
            "EVAL without bindings requires an operation or unit conversion".to_owned(),
        ));
    }
    validate_eval_expr(&prog.expr, max_reg)
}

fn validate_eval_expr(expr: &EvalExpr, max_reg: u8) -> Result<(), ParseError> {
    match expr {
        EvalExpr::Reg(n) => {
            if *n == 0 || *n > max_reg {
                return Err(ParseError::Schema(format!(
                    "unbound register `${n}` (have {max_reg} bindings)"
                )));
            }
            Ok(())
        }
        EvalExpr::Prev
        | EvalExpr::Number(_)
        | EvalExpr::Percent(_)
        | EvalExpr::WithUnit { .. }
        | EvalExpr::Today => Ok(()),
        EvalExpr::DateOf(t) | EvalExpr::DaysIn(t) => {
            TemporalSpec::parse(t).map_err(|e| ParseError::Schema(e.to_string()))?;
            Ok(())
        }
        EvalExpr::Weekday(inner) | EvalExpr::Sqrt(inner) | EvalExpr::Neg(inner) => {
            validate_eval_expr(inner, max_reg)
        }
        EvalExpr::Binary { op, left, right } => {
            if *op == ArithOp::Sub
                && left == right
                && !matches!(
                    left.as_ref(),
                    EvalExpr::Number(_) | EvalExpr::Percent(_) | EvalExpr::WithUnit { .. }
                )
            {
                return Err(ParseError::Schema(
                    "subtracting identical date or register expressions always equals zero"
                        .to_owned(),
                ));
            }
            validate_eval_expr(left, max_reg)?;
            validate_eval_expr(right, max_reg)
        }
        EvalExpr::InUnit { expr: inner, .. } => validate_eval_expr(inner, max_reg),
    }
}

fn validate_table_select(sel: &TableSelect, schema: &AssistSchema) -> Result<(), ParseError> {
    let table = schema
        .table(&sel.table)
        .ok_or_else(|| ParseError::Schema(format!("unknown table `{}`", sel.table)))?;

    validate_operations(sel, table)?;
    if let Some(cond) = &sel.filter {
        validate_bool_expr(cond, table)?;
    }
    if !table.records() && vault_filter(sel).is_none() {
        return Err(ParseError::Schema(
            "vault requires a name or topic with an optional kind, or a date alone".to_owned(),
        ));
    }
    if table.name == "measurement" {
        validate_measurement_select(sel)?;
    }
    Ok(())
}

pub(crate) enum VaultFilter<'a> {
    During(&'a str),
    Named {
        term: &'a str,
        kind: Option<&'a str>,
    },
}

pub(crate) fn vault_filter(sel: &TableSelect) -> Option<VaultFilter<'_>> {
    fn term(expr: &BoolExpr) -> Option<&str> {
        match expr {
            BoolExpr::About(s) | BoolExpr::Ref(RefTarget::Name(s)) if !s.trim().is_empty() => {
                Some(s)
            }
            _ => None,
        }
    }
    fn kind(expr: &BoolExpr) -> Option<&str> {
        match expr {
            BoolExpr::Cmp {
                column,
                op: CmpOp::Eq,
                value: PredValue::Str(s),
            } if column == "kind" => Some(s),
            _ => None,
        }
    }
    match sel.filter.as_ref()? {
        BoolExpr::During(d) => Some(VaultFilter::During(d)),
        BoolExpr::And(a, b) => {
            let (term, kind) = term(a).zip(kind(b)).or_else(|| term(b).zip(kind(a)))?;
            Some(VaultFilter::Named {
                term,
                kind: Some(kind),
            })
        }
        single => Some(VaultFilter::Named {
            term: term(single)?,
            kind: None,
        }),
    }
}

pub(crate) fn validate_operations(
    sel: &TableSelect,
    table: &crate::schema::TableDef,
) -> Result<(), ParseError> {
    let mut aggregates = sel.columns.iter().filter_map(SelectItem::aggregate);
    let (op, field) = aggregates
        .next()
        .map_or((None, None), |(op, field)| (Some(op), field));
    let group = sel.group_by.as_deref();
    let order = sel.order_by.as_ref().map(|o| o.column.as_str());
    if aggregates.next().is_some()
        || !table.supports(op, field, group, order)
        || sel.limit.is_some_and(|limit| {
            !(1..=50).contains(&limit) || !table.records() || (op.is_some() && group.is_none())
        })
    {
        return Err(ParseError::Schema(format!(
            "unsupported grouping, ordering, aggregate or limit on `{}`",
            table.name
        )));
    }
    for item in &sel.columns {
        match item {
            SelectItem::Wildcard if sel.columns.len() != 1 => {
                return Err(ParseError::Schema("select * on its own".to_owned()));
            }
            SelectItem::Column(name)
                if table.column(name).is_none()
                    || (op.is_some() && Some(name.as_str()) != group) =>
            {
                return Err(ParseError::Schema(format!(
                    "invalid selected column `{}.{name}`",
                    table.name
                )));
            }
            _ => {}
        }
    }
    Ok(())
}

fn validate_measurement_select(sel: &TableSelect) -> Result<(), ParseError> {
    use centraid_domain::chat::{ChatMetric, chat_metric};

    fn metric(expr: &BoolExpr) -> Result<Option<ChatMetric>, ParseError> {
        let invalid = || ParseError::Schema("Choose a single health metric.".into());
        match expr {
            BoolExpr::Cmp { column, op, value } if column == "metric" => {
                let (CmpOp::Eq, PredValue::Str(code)) = (op, value) else {
                    return Err(invalid());
                };
                chat_metric(code).map(Some).ok_or_else(invalid)
            }
            BoolExpr::And(left, right) => match (metric(left)?, metric(right)?) {
                (Some(_), Some(_)) => Err(invalid()),
                (left, right) => Ok(left.or(right)),
            },
            BoolExpr::Or(left, right) if metric(left)?.is_some() || metric(right)?.is_some() => {
                Err(invalid())
            }
            _ => Ok(None),
        }
    }

    let metric = sel.filter.as_ref().map(metric).transpose()?.flatten();
    let need_metric = || {
        metric.ok_or_else(|| {
            ParseError::Schema("Choose a health metric before comparing values.".into())
        })
    };
    if sel
        .order_by
        .as_ref()
        .is_some_and(|order| order.column == "value")
    {
        need_metric()?;
    }
    for item in &sel.columns {
        if let SelectItem::Agg { func, column } = item {
            let metric = need_metric()?;
            if column != "value" || (*func == AggFunc::Sum && !metric.additive()) {
                return Err(ParseError::Schema(format!(
                    "Unsupported reduction for {}.",
                    metric.code
                )));
            }
        }
    }
    Ok(())
}

fn validate_bool_expr(expr: &BoolExpr, table: &crate::schema::TableDef) -> Result<(), ParseError> {
    match expr {
        BoolExpr::During(t) => {
            if table.primary_date.is_none() {
                return Err(ParseError::Schema(format!(
                    "table `{}` has no primary date for during()",
                    table.name
                )));
            }
            TemporalSpec::parse(t).map_err(|e| ParseError::Schema(e.to_string()))?;
            Ok(())
        }
        BoolExpr::About(_) | BoolExpr::AboutMatch(_) | BoolExpr::AboutResult(_) => {
            if !table.searchable {
                return Err(ParseError::Schema(format!(
                    "table `{}` does not support about()",
                    table.name
                )));
            }
            if let BoolExpr::AboutMatch(n) = expr
                && !(1..=8).contains(n)
            {
                return Err(ParseError::Schema(format!("invalid match handle `@m{n}`")));
            }
            if let BoolExpr::AboutResult(n) = expr
                && !(1..=5).contains(n)
            {
                return Err(ParseError::Schema(format!("invalid result handle `@r{n}`")));
            }
            Ok(())
        }
        BoolExpr::Ref(r) => {
            if !table.supports_ref() {
                return Err(ParseError::Schema(format!(
                    "table `{}` has no entity reference",
                    table.name
                )));
            }
            if matches!(r, RefTarget::Step(_)) {
                return Err(ParseError::Schema(format!(
                    "step ref not valid in {SELECT_KW}"
                )));
            }
            if let RefTarget::Match(n) = r
                && !(1..=8).contains(n)
            {
                return Err(ParseError::Schema(format!("invalid match handle `@m{n}`")));
            }
            if let RefTarget::Result(n) = r
                && !(1..=5).contains(n)
            {
                return Err(ParseError::Schema(format!("invalid result handle `@r{n}`")));
            }
            Ok(())
        }
        BoolExpr::Not(inner) => match inner.as_ref() {
            BoolExpr::About(_)
            | BoolExpr::AboutMatch(_)
            | BoolExpr::AboutResult(_)
            | BoolExpr::Ref(_) => validate_bool_expr(inner, table),
            _ => Err(ParseError::Schema(
                "NOT only supports about(...) or ref(...)".to_owned(),
            )),
        },
        BoolExpr::And(a, b) | BoolExpr::Or(a, b) => {
            validate_bool_expr(a, table)?;
            validate_bool_expr(b, table)
        }
        BoolExpr::IsNull { column, .. } => {
            let cdef = table
                .columns
                .iter()
                .find(|c| c.name == *column)
                .ok_or_else(|| {
                    ParseError::Schema(format!("unknown column `{column}` on `{}`", table.name))
                })?;
            if cdef.null_test {
                Ok(())
            } else {
                Err(ParseError::Schema(format!(
                    "column `{}.{column}` does not support IS NULL",
                    table.name
                )))
            }
        }
        BoolExpr::Cmp { column, op, value } => {
            let cdef = table
                .columns
                .iter()
                .find(|c| c.name == *column)
                .ok_or_else(|| {
                    ParseError::Schema(format!("unknown column `{column}` on `{}`", table.name))
                })?;
            let allowed = match cdef.filter {
                FilterOps::None => false,
                FilterOps::Equal => *op == CmpOp::Eq,
                FilterOps::Equality => matches!(op, CmpOp::Eq | CmpOp::Ne),
                FilterOps::Range => true,
            };
            if !allowed {
                return Err(ParseError::Schema(format!(
                    "unsupported condition on `{}.{column}`",
                    table.name
                )));
            }
            match (cdef.ty, value) {
                (ColType::Enum(allowed), PredValue::Str(v)) => {
                    if !allowed.contains(&v.as_str()) {
                        return Err(ParseError::Schema(format!(
                            "invalid enum value `{v}` for `{}.{column}`",
                            table.name
                        )));
                    }
                    Ok(())
                }
                (ColType::Bool, PredValue::Bool(_)) => Ok(()),
                (ColType::Date, PredValue::At(t)) => {
                    TemporalSpec::parse(t).map_err(|e| ParseError::Schema(e.to_string()))?;
                    Ok(())
                }
                (ColType::Number | ColType::Money, PredValue::Number(_)) => Ok(()),
                (ColType::Money, PredValue::Str(_)) => Ok(()),
                (ColType::Text, PredValue::Str(_)) => Ok(()),
                (ColType::LinkRef(_), PredValue::Ref(_)) => Ok(()),
                _ => Err(ParseError::Schema(format!(
                    "incompatible predicate value `{value}` for column `{}.{column}`",
                    table.name
                ))),
            }
        }
    }
}

fn validate_do_step(
    step: &DoStep,
    step_idx: usize,
    schema: &AssistSchema,
) -> Result<(), ParseError> {
    let card = schema
        .action(&step.op)
        .ok_or_else(|| ParseError::Schema(format!("unknown action `{}`", step.op)))?;

    let mut seen_keys = std::collections::BTreeSet::new();
    for (arg_name, val) in &step.args {
        if !seen_keys.insert(arg_name.as_str()) {
            return Err(ParseError::Schema(format!(
                "duplicate field `{arg_name}` on `{}`",
                card.op
            )));
        }
        let Some(field) = card.fields.iter().find(|f| f.name == *arg_name) else {
            return Err(ParseError::Schema(format!(
                "unknown field `{arg_name}` on `{}`",
                card.op
            )));
        };
        use crate::manifest::FieldType;
        let valid_ref = |target: &RefTarget| match target {
            RefTarget::Name(title) => !title.trim().is_empty(),
            RefTarget::Match(n) => (1..=8).contains(n),
            RefTarget::Result(n) => (1..=5).contains(n),
            RefTarget::It => true,
            RefTarget::Step(_) => false,
        };
        let valid = match (&field.field_type, val) {
            (FieldType::TextList(max), DoValue::StrList(rows)) => {
                (1..=*max).contains(&rows.len()) && rows.iter().all(|s| !s.trim().is_empty())
            }
            (FieldType::RefList(max), DoValue::RefList(rows)) => {
                (1..=*max).contains(&rows.len()) && rows.iter().all(valid_ref)
            }
            (FieldType::Splits(max), DoValue::Splits(rows)) => {
                (1..=*max).contains(&rows.len())
                    && rows
                        .iter()
                        .all(|row| valid_ref(&row.category_id) && !row.amount.starts_with('-'))
            }
            (FieldType::TextList(_) | FieldType::RefList(_) | FieldType::Splits(_), _)
            | (_, DoValue::StrList(_) | DoValue::RefList(_) | DoValue::Splits(_)) => false,
            _ => true,
        };
        if !valid {
            return Err(ParseError::Schema(format!(
                "invalid list for {}.{arg_name}",
                card.op
            )));
        }
        if card.op.starts_with("task.")
            && arg_name == "priority"
            && !matches!(val, DoValue::Number(n) if matches!(n.as_bytes(), [b'0'..=b'9']))
        {
            return Err(ParseError::Schema(
                "priority must be an integer from 0 to 9".into(),
            ));
        }
        if arg_name == "metric"
            && let crate::manifest::FieldType::Enum(options) = &field.field_type
            && !matches!(val, DoValue::Ident(metric) if options.contains(metric))
        {
            return Err(ParseError::Schema(format!(
                "invalid metric on `{}`",
                card.op
            )));
        }
        match val {
            DoValue::At(t) => {
                TemporalSpec::parse(t).map_err(|e| ParseError::Schema(e.to_string()))?;
            }
            DoValue::Interval(iv) => {
                if !centraid_domain::chat::accepts_interval(&card.op, arg_name) {
                    return Err(ParseError::Schema(format!(
                        "no interval on {}.{arg_name}",
                        card.op
                    )));
                }
                let delta =
                    IntervalSpec::parse(iv).map_err(|e| ParseError::Schema(e.to_string()))?;
                if arg_name == "ends" && !(1..=1440).contains(&delta.total_minutes()) {
                    return Err(ParseError::Schema(
                        "event duration must be positive and at most a day".into(),
                    ));
                }
            }
            DoValue::Ref(RefTarget::Step(n)) => {
                if usize::from(*n) == 0 || usize::from(*n) > step_idx {
                    return Err(ParseError::Schema(format!(
                        "invalid step reference `${n}` in step {}",
                        step_idx + 1
                    )));
                }
            }
            DoValue::Ref(RefTarget::Match(n)) => {
                if !(1..=8).contains(n) {
                    return Err(ParseError::Schema(format!("invalid match handle `@m{n}`")));
                }
            }
            DoValue::Ref(RefTarget::Result(n)) => {
                if !(1..=5).contains(n) {
                    return Err(ParseError::Schema(format!("invalid result handle `@r{n}`")));
                }
            }
            DoValue::SelectIds(sel) => {
                if !supports_bulk_subquery(&card.op) {
                    return Err(ParseError::Schema(format!(
                        "action `{}` does not accept {SELECT_KW} subquery",
                        card.op
                    )));
                }
                validate_table_select(sel, schema)?;
            }
            DoValue::Ident(enum_val) => {
                if let crate::manifest::FieldType::Enum(vals) = &field.field_type
                    && !vals.iter().any(|v| v == enum_val)
                {
                    return Err(ParseError::Schema(format!(
                        "invalid enum `{enum_val}` on `{}.{arg_name}`",
                        card.op
                    )));
                }
            }
            _ => {}
        }
    }

    if matches!(card.op.as_str(), "measurement.add" | "measurement.clear") {
        let metric = step
            .args
            .iter()
            .find_map(|(name, value)| match value {
                DoValue::Ident(code) if name == "metric" => {
                    centraid_domain::chat::chat_metric(code)
                }
                _ => None,
            })
            .ok_or_else(|| ParseError::Schema("Choose a health metric.".into()))?;
        for (name, value) in &step.args {
            let valid = match name.as_str() {
                "day" => !metric.timed && matches!(value, DoValue::At(_)),
                "at" => metric.timed && matches!(value, DoValue::At(_)),
                "value" => matches!(value, DoValue::Number(_)),
                "metric" => true,
                _ => false,
            };
            if !valid {
                return Err(ParseError::Schema(format!(
                    "Invalid {name} for {}.",
                    metric.code
                )));
            }
        }
    }
    crate::schema::validate_arguments(card, &seen_keys).map_err(ParseError::Schema)
}

struct Parser<'a> {
    src: &'a str,
    pos: usize,
}

impl<'a> Parser<'a> {
    fn new(src: &'a str) -> Self {
        Self { src, pos: 0 }
    }

    fn rest(&self) -> &'a str {
        &self.src[self.pos..]
    }

    fn is_eof(&self) -> bool {
        self.pos >= self.src.len()
    }

    fn skip_ws(&mut self) {
        while let Some(b) = self.src.as_bytes().get(self.pos) {
            if b.is_ascii_whitespace() {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn starts_with_ci_kw(&self, kw: &str) -> bool {
        let rest = self.rest().as_bytes();
        let kw_b = kw.as_bytes();
        let Some(head) = rest.get(..kw_b.len()) else {
            return false;
        };
        if !head.eq_ignore_ascii_case(kw_b) {
            return false;
        }
        rest.get(kw_b.len())
            .is_none_or(|b| !b.is_ascii_alphanumeric() && *b != b'_')
    }

    fn eat_kw(&mut self, kw: &str) -> bool {
        self.skip_ws();
        if self.starts_with_ci_kw(kw) {
            self.pos += kw.len();
            true
        } else {
            false
        }
    }

    fn eat_char(&mut self, ch: char) -> bool {
        self.skip_ws();
        if self.rest().starts_with(ch) {
            self.pos += ch.len_utf8();
            true
        } else {
            false
        }
    }

    fn expect_char(&mut self, ch: char) -> Result<(), ParseError> {
        self.skip_ws();
        if self.rest().starts_with(ch) {
            self.pos += ch.len_utf8();
            Ok(())
        } else {
            Err(self.err(&format!("'{ch}'")))
        }
    }

    fn expect_kw(&mut self, kw: &str) -> Result<(), ParseError> {
        if self.eat_kw(kw) {
            Ok(())
        } else {
            Err(self.err(kw))
        }
    }

    fn err(&self, expected: &str) -> ParseError {
        if self.is_eof() {
            ParseError::Eof
        } else {
            let snippet: String = self.rest().chars().take(24).collect();
            ParseError::Unexpected {
                pos: self.pos,
                found: snippet,
                expected: expected.to_owned(),
            }
        }
    }

    fn parse_statement(&mut self) -> Result<Statement, ParseError> {
        self.skip_ws();
        if self.rest().starts_with('$') || self.starts_with_ci_kw(EVAL_KW) {
            Ok(Statement::Eval(self.parse_eval_program()?))
        } else if self.starts_with_ci_kw(SELECT_KW) {
            Ok(Statement::Select(self.parse_select()?))
        } else if self.starts_with_ci_kw("do") {
            Ok(Statement::Do(self.parse_do()?))
        } else if self.starts_with_ci_kw("OPEN") {
            self.eat_kw("OPEN");
            self.expect_char('(')?;
            let id = self.parse_double_str()?;
            self.expect_char(')')?;
            Ok(Statement::Open(id))
        } else if self.starts_with_ci_kw("MORE") {
            self.eat_kw("MORE");
            self.expect_char('(')?;
            self.expect_char(')')?;
            Ok(Statement::More)
        } else if self.starts_with_ci_kw("CHAT") {
            self.eat_kw("CHAT");
            self.expect_char('(')?;
            self.expect_char(')')?;
            Ok(Statement::Chat)
        } else if self.starts_with_ci_kw("CLARIFY") {
            self.eat_kw("CLARIFY");
            self.expect_char('(')?;
            self.expect_char(')')?;
            Ok(Statement::Clarify)
        } else if self.starts_with_ci_kw("UNDO") {
            self.eat_kw("UNDO");
            self.expect_char('(')?;
            self.expect_char(')')?;
            Ok(Statement::Undo)
        } else if self.starts_with_ci_kw("CANCEL") {
            self.eat_kw("CANCEL");
            self.expect_char('(')?;
            self.expect_char(')')?;
            Ok(Statement::Cancel)
        } else {
            Err(self.err(&format!(
                "{SELECT_KW}, {EVAL_KW}, do, OPEN, MORE, CHAT, CLARIFY, UNDO, or CANCEL"
            )))
        }
    }

    fn parse_eval_program(&mut self) -> Result<EvalProgram, ParseError> {
        let mut bindings = Vec::new();
        loop {
            self.skip_ws();
            if !self.rest().starts_with('$') {
                break;
            }
            self.pos += 1;
            let reg_idx = self.parse_uint()?;
            let expected_idx = u32::try_from(bindings.len() + 1).unwrap_or(0);
            if reg_idx != expected_idx {
                return Err(ParseError::Unexpected {
                    pos: self.pos,
                    found: format!("${reg_idx}"),
                    expected: format!("${expected_idx}"),
                });
            }
            self.expect_char('=')?;
            self.expect_kw(SELECT_KW)?;
            let sel = self.parse_table_select_body()?;
            self.expect_char(';')?;
            bindings.push(sel);
        }
        self.expect_kw(EVAL_KW)?;
        let expr = self.parse_eval_expr()?;
        Ok(EvalProgram { bindings, expr })
    }

    fn parse_select(&mut self) -> Result<SelectStmt, ParseError> {
        self.expect_kw(SELECT_KW)?;
        self.skip_ws();

        if self.starts_with_ci_kw("free_at") {
            self.eat_kw("free_at");
            self.expect_char('(')?;
            let t = self.parse_single_str()?;
            self.expect_char(')')?;
            return Ok(SelectStmt::FreeAt(t));
        }
        if self.starts_with_ci_kw("clashes_at") {
            self.eat_kw("clashes_at");
            self.expect_char('(')?;
            let t = self.parse_single_str()?;
            self.expect_char(')')?;
            return Ok(SelectStmt::ClashesAt(t));
        }

        let table_sel = self.parse_table_select_body()?;
        Ok(SelectStmt::Table(Box::new(table_sel)))
    }

    fn parse_table_select_body(&mut self) -> Result<TableSelect, ParseError> {
        let mut columns = Vec::new();
        loop {
            columns.push(self.parse_select_item()?);
            if !self.eat_char(',') {
                break;
            }
        }
        self.expect_kw("FROM")?;
        let table = self.parse_ident()?;
        let filter = if self.eat_kw("WHERE") {
            Some(self.parse_or_expr()?)
        } else {
            None
        };
        let group_by = if self.eat_kw("GROUP") {
            self.expect_kw("BY")?;
            Some(self.parse_ident()?)
        } else {
            None
        };
        let order_by = if self.eat_kw("ORDER") {
            self.expect_kw("BY")?;
            let col = self.parse_ident()?;
            let dir = if self.eat_kw("DESC") {
                SortDir::Desc
            } else {
                let _ = self.eat_kw("ASC");
                SortDir::Asc
            };
            Some(OrderSpec { column: col, dir })
        } else {
            None
        };
        let limit = if self.eat_kw("LIMIT") {
            let num = self.parse_uint()?;
            Some(num)
        } else {
            None
        };
        Ok(TableSelect {
            columns,
            table,
            filter,
            group_by,
            order_by,
            limit,
        })
    }

    fn parse_select_item(&mut self) -> Result<SelectItem, ParseError> {
        self.skip_ws();
        if self.eat_char('*') {
            return Ok(SelectItem::Wildcard);
        }
        let ident = self.parse_ident()?;
        self.skip_ws();
        if self.eat_char('(') {
            self.skip_ws();
            if ident.eq_ignore_ascii_case("count") && self.eat_char('*') {
                self.expect_char(')')?;
                return Ok(SelectItem::CountStar);
            }
            let func = match ident.to_ascii_lowercase().as_str() {
                "sum" => AggFunc::Sum,
                "avg" => AggFunc::Avg,
                "min" => AggFunc::Min,
                "max" => AggFunc::Max,
                _ => {
                    return Err(ParseError::Unexpected {
                        pos: self.pos,
                        found: ident,
                        expected: "count, sum, avg, min, or max".to_owned(),
                    });
                }
            };
            let col = self.parse_ident()?;
            self.expect_char(')')?;
            Ok(SelectItem::Agg { func, column: col })
        } else {
            Ok(SelectItem::Column(ident))
        }
    }

    fn parse_or_expr(&mut self) -> Result<BoolExpr, ParseError> {
        let mut lhs = self.parse_and_expr()?;
        while self.eat_kw("OR") {
            let rhs = self.parse_and_expr()?;
            lhs = BoolExpr::Or(Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn parse_and_expr(&mut self) -> Result<BoolExpr, ParseError> {
        let mut lhs = self.parse_bool_atom()?;
        while self.eat_kw("AND") {
            let rhs = self.parse_bool_atom()?;
            lhs = BoolExpr::And(Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn parse_bool_atom(&mut self) -> Result<BoolExpr, ParseError> {
        self.skip_ws();
        if self.eat_char('(') {
            let inner = self.parse_or_expr()?;
            self.expect_char(')')?;
            return Ok(inner);
        }
        if self.starts_with_ci_kw("not") {
            self.eat_kw("not");
            self.skip_ws();
            let inner = if self.starts_with_ci_kw("about") {
                self.eat_kw("about");
                self.expect_char('(')?;
                let expr = self.parse_about_arg()?;
                self.expect_char(')')?;
                expr
            } else if self.starts_with_ci_kw("ref") {
                BoolExpr::Ref(self.parse_ref_target()?)
            } else {
                return Err(self.err("about(...) or ref(...) after NOT"));
            };
            return Ok(BoolExpr::Not(Box::new(inner)));
        }
        if self.starts_with_ci_kw("during") {
            self.eat_kw("during");
            self.expect_char('(')?;
            let t = self.parse_single_str()?;
            self.expect_char(')')?;
            return Ok(BoolExpr::During(t));
        }
        if self.starts_with_ci_kw("about") {
            self.eat_kw("about");
            self.expect_char('(')?;
            let expr = self.parse_about_arg()?;
            self.expect_char(')')?;
            return Ok(expr);
        }
        if self.starts_with_ci_kw("ref") {
            let r = self.parse_ref_target()?;
            return Ok(BoolExpr::Ref(r));
        }

        let col = self.parse_ident()?;
        if self.eat_kw("IS") {
            let negated = self.eat_kw("NOT");
            self.expect_kw("NULL")?;
            return Ok(BoolExpr::IsNull {
                column: col,
                negated,
            });
        }
        let op = self.parse_cmp_op()?;
        let val = self.parse_pred_value()?;
        Ok(BoolExpr::Cmp {
            column: col,
            op,
            value: val,
        })
    }

    fn parse_about_arg(&mut self) -> Result<BoolExpr, ParseError> {
        self.skip_ws();
        if let Some(n) = self.try_parse_prefixed_handle("@m") {
            Ok(BoolExpr::AboutMatch(n))
        } else if let Some(n) = self.try_parse_prefixed_handle("@r") {
            Ok(BoolExpr::AboutResult(n))
        } else {
            Ok(BoolExpr::About(self.parse_single_str()?))
        }
    }

    fn try_parse_prefixed_handle(&mut self, prefix: &str) -> Option<u8> {
        let rest = self.rest();
        let after = rest.strip_prefix(prefix)?;
        let digits_len = after.bytes().take_while(u8::is_ascii_digit).count();
        if digits_len == 0 {
            return None;
        }
        let n: u8 = after[..digits_len].parse().ok()?;
        let next = after.as_bytes().get(digits_len);
        if next.is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_') {
            return None;
        }
        self.pos += prefix.len() + digits_len;
        Some(n)
    }

    fn parse_cmp_op(&mut self) -> Result<CmpOp, ParseError> {
        self.skip_ws();
        let rest = self.rest();
        if rest.starts_with("!=") {
            self.pos += 2;
            Ok(CmpOp::Ne)
        } else if rest.starts_with("<=") {
            self.pos += 2;
            Ok(CmpOp::Le)
        } else if rest.starts_with(">=") {
            self.pos += 2;
            Ok(CmpOp::Ge)
        } else if rest.starts_with('=') {
            self.pos += 1;
            Ok(CmpOp::Eq)
        } else if rest.starts_with('<') {
            self.pos += 1;
            Ok(CmpOp::Lt)
        } else if rest.starts_with('>') {
            self.pos += 1;
            Ok(CmpOp::Gt)
        } else {
            Err(self.err("comparison operator"))
        }
    }

    fn parse_pred_value(&mut self) -> Result<PredValue, ParseError> {
        self.skip_ws();
        if self.starts_with_ci_kw("at") {
            self.eat_kw("at");
            self.expect_char('(')?;
            let t = self.parse_single_str()?;
            self.expect_char(')')?;
            Ok(PredValue::At(t))
        } else if self.starts_with_ci_kw("ref") {
            Ok(PredValue::Ref(self.parse_ref_target()?))
        } else if self.eat_kw("true") {
            Ok(PredValue::Bool(true))
        } else if self.eat_kw("false") {
            Ok(PredValue::Bool(false))
        } else if self.rest().starts_with('\'') {
            Ok(PredValue::Str(self.parse_single_str()?))
        } else {
            Ok(PredValue::Number(self.parse_number_lit()?))
        }
    }

    fn parse_ref_target(&mut self) -> Result<RefTarget, ParseError> {
        self.expect_kw("ref")?;
        self.expect_char('(')?;
        self.skip_ws();
        let target = if self.eat_kw("it") {
            RefTarget::It
        } else if let Some(n) = self.try_parse_prefixed_handle("@m") {
            RefTarget::Match(n)
        } else if let Some(n) = self.try_parse_prefixed_handle("@r") {
            RefTarget::Result(n)
        } else {
            let s = self.parse_single_str()?;
            if let Some(digits) = s.strip_prefix("@m")
                && !digits.is_empty()
                && digits.bytes().all(|b| b.is_ascii_digit())
                && let Ok(n) = digits.parse::<u8>()
            {
                RefTarget::Match(n)
            } else if let Some(digits) = s.strip_prefix("@r")
                && !digits.is_empty()
                && digits.bytes().all(|b| b.is_ascii_digit())
                && let Ok(n) = digits.parse::<u8>()
            {
                RefTarget::Result(n)
            } else {
                RefTarget::Name(s)
            }
        };
        self.expect_char(')')?;
        Ok(target)
    }

    fn parse_eval_expr(&mut self) -> Result<EvalExpr, ParseError> {
        let mut expr = self.parse_eval_add()?;
        while self.eat_kw("in") {
            let unit = self.parse_target_unit()?;
            expr = EvalExpr::InUnit {
                expr: Box::new(expr),
                unit,
            };
        }
        Ok(expr)
    }

    fn parse_eval_add(&mut self) -> Result<EvalExpr, ParseError> {
        let mut lhs = self.parse_eval_mul()?;
        loop {
            if self.eat_char('+') {
                let rhs = self.parse_eval_mul()?;
                lhs = EvalExpr::Binary {
                    op: ArithOp::Add,
                    left: Box::new(lhs),
                    right: Box::new(rhs),
                };
            } else if self.eat_char('-') {
                let rhs = self.parse_eval_mul()?;
                lhs = EvalExpr::Binary {
                    op: ArithOp::Sub,
                    left: Box::new(lhs),
                    right: Box::new(rhs),
                };
            } else {
                break;
            }
        }
        Ok(lhs)
    }

    fn parse_eval_mul(&mut self) -> Result<EvalExpr, ParseError> {
        let mut lhs = self.parse_eval_unary()?;
        loop {
            if self.eat_char('*') {
                let rhs = self.parse_eval_unary()?;
                lhs = EvalExpr::Binary {
                    op: ArithOp::Mul,
                    left: Box::new(lhs),
                    right: Box::new(rhs),
                };
            } else if self.eat_char('/') {
                let rhs = self.parse_eval_unary()?;
                lhs = EvalExpr::Binary {
                    op: ArithOp::Div,
                    left: Box::new(lhs),
                    right: Box::new(rhs),
                };
            } else {
                break;
            }
        }
        Ok(lhs)
    }

    fn parse_eval_unary(&mut self) -> Result<EvalExpr, ParseError> {
        self.skip_ws();
        if self.eat_char('-') {
            return Ok(EvalExpr::Neg(Box::new(self.parse_eval_unary()?)));
        }
        self.parse_eval_atom()
    }

    fn parse_eval_atom(&mut self) -> Result<EvalExpr, ParseError> {
        self.skip_ws();
        if self.eat_char('(') {
            let inner = self.parse_eval_expr()?;
            self.expect_char(')')?;
            return Ok(inner);
        }
        if self.rest().starts_with('$') {
            if self.rest().strip_prefix("$prev").is_some_and(|after| {
                after
                    .as_bytes()
                    .first()
                    .is_none_or(|b| !b.is_ascii_alphanumeric() && *b != b'_')
            }) {
                self.pos += 5;
                return Ok(EvalExpr::Prev);
            }
            self.pos += 1;
            let n = self.parse_uint()?;
            let reg = u8::try_from(n).map_err(|_| self.err("register $1, $2, or $prev"))?;
            return Ok(EvalExpr::Reg(reg));
        }
        if self.starts_with_ci_kw("today") {
            self.eat_kw("today");
            self.expect_char('(')?;
            self.expect_char(')')?;
            return Ok(EvalExpr::Today);
        }
        if self.starts_with_ci_kw("date") {
            self.eat_kw("date");
            self.expect_char('(')?;
            let t = self.parse_single_str()?;
            self.expect_char(')')?;
            return Ok(EvalExpr::DateOf(t));
        }
        if self.starts_with_ci_kw("days") {
            let save = self.pos;
            self.eat_kw("days");
            if self.eat_char('(') {
                let t = self.parse_single_str()?;
                self.expect_char(')')?;
                return Ok(EvalExpr::DaysIn(t));
            }
            self.pos = save;
        }
        if self.starts_with_ci_kw("weekday") {
            self.eat_kw("weekday");
            self.expect_char('(')?;
            self.skip_ws();
            let inner = if self.rest().starts_with('\'') {
                EvalExpr::DateOf(self.parse_single_str()?)
            } else {
                self.parse_eval_expr()?
            };
            self.expect_char(')')?;
            return Ok(EvalExpr::Weekday(Box::new(inner)));
        }
        let num = self.parse_number_lit()?;
        if self.rest().starts_with('%') {
            self.pos += 1;
            return Ok(EvalExpr::Percent(num));
        }
        if let Some(unit) = self.try_parse_source_unit() {
            return Ok(EvalExpr::WithUnit { value: num, unit });
        }
        Ok(EvalExpr::Number(num))
    }

    fn try_parse_source_unit(&mut self) -> Option<DimUnit> {
        let save = self.pos;
        self.skip_ws();
        let ident = self.parse_ident().ok()?;
        let unit = DimUnit::parse(&ident)?;
        if unit == DimUnit::Percent {
            self.pos = save;
            return None;
        }
        if ident.eq_ignore_ascii_case("in") {
            let after_in = self.pos;
            if self.eat_kw("in") {
                self.pos = after_in;
                return Some(DimUnit::In);
            }
            let probe = self.pos;
            let followed_by_target_unit = self.parse_target_unit().is_ok();
            self.pos = probe;
            if followed_by_target_unit {
                self.pos = save;
                return None;
            }
        }
        Some(unit)
    }

    fn parse_target_unit(&mut self) -> Result<DimUnit, ParseError> {
        self.skip_ws();
        if self.eat_char('%') {
            return Ok(DimUnit::Percent);
        }
        let ident = self.parse_ident()?;
        DimUnit::parse(&ident).ok_or_else(|| ParseError::Unexpected {
            pos: self.pos,
            found: ident,
            expected: "unit".to_owned(),
        })
    }

    fn parse_do(&mut self) -> Result<Vec<DoStep>, ParseError> {
        self.expect_kw("do")?;
        self.expect_char('(')?;
        let mut steps = Vec::new();
        loop {
            steps.push(self.parse_do_step()?);
            if !self.eat_char(',') {
                break;
            }
        }
        self.expect_char(')')?;
        Ok(steps)
    }

    fn parse_do_step(&mut self) -> Result<DoStep, ParseError> {
        let op = self.parse_op_name()?;
        self.expect_char('(')?;
        let mut args = Vec::new();
        self.skip_ws();
        if !self.rest().starts_with(')') {
            loop {
                let k = self.parse_ident()?;
                self.expect_char('=')?;
                let v = self.parse_do_value()?;
                args.push((k, v));
                if !self.eat_char(',') {
                    break;
                }
            }
        }
        self.expect_char(')')?;
        Ok(DoStep { op, args })
    }

    fn parse_split(&mut self) -> Result<crate::ast::Split, ParseError> {
        use crate::ast::{Flow, Split};
        self.expect_char('{')?;
        self.expect_kw("category_id")?;
        self.expect_char('=')?;
        let category_id = self.parse_ref_target()?;
        self.expect_char(',')?;
        self.expect_kw("amount")?;
        self.expect_char('=')?;
        let amount = self.parse_number_lit()?;
        self.expect_char(',')?;
        self.expect_kw("flow")?;
        self.expect_char('=')?;
        let flow = if self.eat_kw("out") {
            Flow::Out
        } else {
            self.expect_kw("in")?;
            Flow::In
        };
        let memo = if self.eat_char(',') {
            self.expect_kw("memo")?;
            self.expect_char('=')?;
            Some(self.parse_single_str()?)
        } else {
            None
        };
        self.expect_char('}')?;
        Ok(Split {
            category_id,
            amount,
            flow,
            memo,
        })
    }

    fn list<T>(
        &mut self,
        read: fn(&mut Self) -> Result<T, ParseError>,
    ) -> Result<Vec<T>, ParseError> {
        let mut items = vec![read(self)?];
        while self.eat_char(',') {
            items.push(read(self)?);
        }
        self.expect_char(']')?;
        Ok(items)
    }

    fn parse_do_value(&mut self) -> Result<DoValue, ParseError> {
        self.skip_ws();
        if self.starts_with_ci_kw("ref") {
            return Ok(DoValue::Ref(self.parse_ref_target()?));
        }
        if self.rest().starts_with('$') {
            self.pos += 1;
            let n = self.parse_uint()?;
            let step = u8::try_from(n).map_err(|_| self.err("small step ref"))?;
            return Ok(DoValue::Ref(RefTarget::Step(step)));
        }
        if self.eat_char('(') {
            self.expect_kw(SELECT_KW)?;
            let sel = self.parse_table_select_body()?;
            self.expect_char(')')?;
            return Ok(DoValue::SelectIds(Box::new(sel)));
        }
        if self.starts_with_ci_kw("at") {
            self.eat_kw("at");
            self.expect_char('(')?;
            let t = self.parse_single_str()?;
            self.expect_char(')')?;
            return Ok(DoValue::At(t));
        }
        if self.starts_with_ci_kw("interval") {
            self.eat_kw("interval");
            let iv = self.parse_single_str()?;
            return Ok(DoValue::Interval(iv));
        }
        if self.eat_char('[') {
            self.skip_ws();
            return if self.rest().starts_with('{') {
                self.list(Self::parse_split).map(DoValue::Splits)
            } else if self.starts_with_ci_kw("ref") {
                self.list(Self::parse_ref_target).map(DoValue::RefList)
            } else {
                self.list(Self::parse_single_str).map(DoValue::StrList)
            };
        }
        if self.rest().starts_with('\'') {
            return Ok(DoValue::Str(self.parse_single_str()?));
        }
        if self.rest().starts_with('"') {
            return Ok(DoValue::Str(self.parse_double_str()?));
        }
        if self.eat_kw("true") {
            return Ok(DoValue::Bool(true));
        }
        if self.eat_kw("false") {
            return Ok(DoValue::Bool(false));
        }
        if self
            .rest()
            .as_bytes()
            .first()
            .is_some_and(|b| b.is_ascii_digit() || *b == b'-')
        {
            return Ok(DoValue::Number(self.parse_number_lit()?));
        }
        Ok(DoValue::Ident(self.parse_do_ident()?))
    }

    fn parse_do_ident(&mut self) -> Result<String, ParseError> {
        self.skip_ws();
        let start = self.pos;
        while let Some(b) = self.src.as_bytes().get(self.pos) {
            if b.is_ascii_alphanumeric() || matches!(*b, b'_' | b'-' | b'/' | b'.' | b'+') {
                self.pos += 1;
            } else {
                break;
            }
        }
        if self.pos == start {
            Err(self.err("identifier"))
        } else {
            Ok(self.src[start..self.pos].to_owned())
        }
    }

    fn parse_ident(&mut self) -> Result<String, ParseError> {
        self.skip_ws();
        let start = self.pos;
        while let Some(b) = self.src.as_bytes().get(self.pos) {
            if b.is_ascii_alphanumeric() || *b == b'_' {
                self.pos += 1;
            } else {
                break;
            }
        }
        if self.pos == start {
            Err(self.err("identifier"))
        } else {
            Ok(self.src[start..self.pos].to_owned())
        }
    }

    fn parse_op_name(&mut self) -> Result<String, ParseError> {
        self.skip_ws();
        let start = self.pos;
        while let Some(b) = self.src.as_bytes().get(self.pos) {
            if b.is_ascii_alphanumeric() || matches!(*b, b'_' | b'.' | b'/') {
                self.pos += 1;
            } else {
                break;
            }
        }
        if self.pos == start {
            Err(self.err("action name"))
        } else {
            Ok(self.src[start..self.pos].to_owned())
        }
    }

    fn parse_uint(&mut self) -> Result<u32, ParseError> {
        self.skip_ws();
        let start = self.pos;
        while let Some(b) = self.src.as_bytes().get(self.pos) {
            if b.is_ascii_digit() {
                self.pos += 1;
            } else {
                break;
            }
        }
        if self.pos == start {
            return Err(self.err("unsigned integer"));
        }
        self.src[start..self.pos]
            .parse::<u32>()
            .map_err(|_| self.err("u32"))
    }

    fn parse_number_lit(&mut self) -> Result<String, ParseError> {
        self.skip_ws();
        let start = self.pos;
        if self.rest().starts_with('-') {
            self.pos += 1;
        }
        let digits_start = self.pos;
        while let Some(b) = self.src.as_bytes().get(self.pos) {
            if b.is_ascii_digit() {
                self.pos += 1;
            } else {
                break;
            }
        }
        if self.pos == digits_start {
            self.pos = start;
            return Err(self.err("number"));
        }
        if self.rest().starts_with('.') {
            self.pos += 1;
            while let Some(b) = self.src.as_bytes().get(self.pos) {
                if b.is_ascii_digit() {
                    self.pos += 1;
                } else {
                    break;
                }
            }
        }
        Ok(self.src[start..self.pos].to_owned())
    }

    fn parse_single_str(&mut self) -> Result<String, ParseError> {
        self.expect_char('\'')?;
        let mut out = String::new();
        while !self.is_eof() {
            let ch = self.rest().chars().next().unwrap();
            self.pos += ch.len_utf8();
            if ch == '\'' {
                if self.rest().starts_with('\'') {
                    self.pos += 1;
                    out.push('\'');
                } else {
                    return Ok(out);
                }
            } else {
                out.push(ch);
            }
        }
        Err(ParseError::Eof)
    }

    fn parse_double_str(&mut self) -> Result<String, ParseError> {
        self.expect_char('"')?;
        let mut out = String::new();
        let mut escaped = false;
        while !self.is_eof() {
            let ch = self.rest().chars().next().unwrap();
            self.pos += ch.len_utf8();
            if escaped {
                out.push(ch);
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                return Ok(out);
            } else {
                out.push(ch);
            }
        }
        Err(ParseError::Eof)
    }
}

#[cfg(test)]
mod tests {
    use centraid_domain::chat_dialect as dialect;

    use super::*;

    #[test]
    fn budget_identity_is_category_month_and_currency_only() {
        let schema = AssistSchema::compiled();
        for invalid in [
            dialect::select_cols("id", "budget"),
            dialect::select_where("*", "budget", "id = ref('Groceries')"),
            dialect::select_where("*", "budget", "id IS NOT NULL"),
        ] {
            let parsed = parse_statement(&invalid).unwrap();
            assert!(validate_statement(&parsed, schema).is_err(), "{invalid}");
        }
        let read = dialect::select_where(
            "category_id, month, currency, amount, spent, remaining",
            "budget",
            "currency = 'KWD'",
        );
        validate_statement(&parse_statement(&read).unwrap(), schema).unwrap();
    }

    #[test]
    fn only_complete_unambiguous_calculations_are_direct() {
        for input in [
            "16 + 9",
            "What is 12.5% of 200?",
            "calculate 144/12",
            "(35 + 15) × 4",
            "8÷2",
            "20 percent of 5",
            "convert 10 km to miles",
            "100 f in c",
        ] {
            assert!(calculation(input).is_some(), "{input}");
        }
        for input in [
            "2026-12-19",
            "12/05",
            "2026",
            "1+2 and add a task",
            "18% of 50 + 5",
            "5 +",
            "0.0000001 * 2",
            "20% of rent",
            "1+2; CHAT()",
            "1..0 + 2",
            "convert my longest run to miles",
        ] {
            assert!(calculation(input).is_none(), "{input}");
        }
    }

    #[test]
    fn round5_statements_parse_and_validate_against_schema() {
        let schema = AssistSchema::compiled();
        let stmts = [
            dialect::select_where("*", "task", "status = 'open' AND during('overdue')"),
            dialect::select_where(
                "day, value",
                "measurement",
                "metric = 'steps' AND (during('last monday') OR during('last tuesday'))",
            ),
            format!(
                "{} ORDER BY amount DESC LIMIT 1",
                dialect::select_where("*", "txn", "flow = 'out' AND during('this year')")
            ),
            format!(
                "{} GROUP BY category_id",
                dialect::select_where(
                    "category_id, sum(amount)",
                    "txn",
                    "(about('groceries') OR about('fuel')) AND during('last month')"
                )
            ),
            dialect::select_where("*", "event", "during('day after tomorrow')"),
            dialect::select_where(
                "sum(amount)",
                "txn",
                "flow = 'out' AND about('electricity')",
            ),
            dialect::eval_expr("18% * 2450"),
            dialect::eval_expr("10 km in mi"),
            dialect::eval_expr("10 in in cm"),
            dialect::eval_expr("date('christmas eve') - today()"),
            dialect::eval_expr("today() + 5 days"),
            dialect::eval_expr("weekday('christmas')"),
            dialect::eval_with(
                &[&dialect::select_where(
                    "sum(amount)",
                    "txn",
                    "flow = 'out' AND during('this month')",
                )],
                "$1 / days('this month')",
            ),
            dialect::eval_with(
                &[
                    &dialect::select_where(
                        "sum(amount)",
                        "txn",
                        "flow = 'out' AND during('december')",
                    ),
                    &dialect::select_where(
                        "sum(amount)",
                        "txn",
                        "flow = 'out' AND about('groceries') AND during('december')",
                    ),
                ],
                "($2 / $1) in %",
            ),
            "do(event.edit(id=ref('coffee'), starts=at('today 17:00')))".to_owned(),
            "do(note.append(id=ref('groceries'), items=['milk', 'eggs']))".to_owned(),
            "do(task.edit(id=ref('dentist call'), due=interval '2 hours'))".to_owned(),
            "do(entity.trash(id=ref('pick up dry cleaning')))".to_owned(),
            dialect::select_where("*", "vault", "about('passport')"),
            dialect::select_scalar("free_at('tomorrow 14:30')"),
            format!(
                "do(event.cancel(id={}))",
                dialect::subquery_ids("event", Some("during('tomorrow')"))
            ),
            "do(note.add(title='Packing list'), flag.set/starred(id=$1))".to_owned(),
            "OPEN(\"locker.wall\")".to_owned(),
            "CHAT()".to_owned(),
            "MORE()".to_owned(),
            "UNDO()".to_owned(),
            "CANCEL()".to_owned(),
        ];

        for raw in stmts {
            let parsed = parse_statement(&raw).unwrap_or_else(|e| panic!("parse {raw}: {e}"));
            validate_statement(&parsed, schema).unwrap_or_else(|e| panic!("validate {raw}: {e}"));
            let roundtrip = parsed.to_string();
            let reparsed =
                parse_statement(&roundtrip).unwrap_or_else(|e| panic!("reparse {roundtrip}: {e}"));
            assert_eq!(parsed, reparsed, "{raw}");
        }
    }

    #[test]
    fn structured_inputs_are_typed_bounded_and_lossless() {
        let schema = AssistSchema::compiled();
        let valid = |ir: &str| {
            parse_statement(ir)
                .and_then(|s| validate_statement(&s, schema))
                .is_ok()
        };
        let split = |rows: &str| format!("do(txn.split(id=ref('Cash'), splits=[{rows}]))");
        let part =
            "{category_id=ref('Food: café, Joe''s'), amount=7.53, flow=out, memo='bread, milk'}";
        let call = split(&format!(
            "{part}, {{category_id=ref(@m1), amount=2, flow=in}}"
        ));
        assert!(valid(&call));
        assert_eq!(parse_statement(&call).unwrap().to_string(), call);
        for bad in [
            "do(txn.split(id=ref('Cash'), splits='Food: 7 out'))",
            "do(txn.split(id=ref('Cash'), splits=[{category_id=ref('Food'), amount=7, flow=bad}]))",
            "do(event.add(title='Meet', starts=at('today'), guests=ref(@m1)))",
            "do(touch.add(people=[ref(@m9)]))",
            "do(note.append(id=ref('Trip'), items=['a', ' ']))",
            "do(note.append(id=ref('Trip'), items=[ref('a')]))",
            "do(task.add(title=['a']))",
        ] {
            assert!(!valid(bad), "{bad}");
        }
        for (before, item, after, n) in [
            (
                "do(txn.split(id=ref('Cash'), splits=[",
                part,
                "]))",
                50usize,
            ),
            (
                "do(event.add(title='Meet', starts=at('today'), guests=[",
                "ref('P')",
                "]))",
                100,
            ),
            ("do(note.append(id=ref('Trip'), items=[", "'x'", "]))", 512),
        ] {
            let at = |count| format!("{before}{}{after}", vec![item; count].join(", "));
            assert!(valid(&at(n)), "{before}");
            assert!(!valid(&at(n + 1)), "{before}");
        }
    }

    #[test]
    fn task_priority_is_a_single_digit_for_add_and_edit() {
        for op in ["task.add(title='Test'", "task.edit(id=ref('Test')"] {
            for value in ["high", "low", "none", "10", "1.5", "'3'", "false"] {
                let bad = format!("do({op}, priority={value}))");
                assert!(
                    parse_statement(&bad)
                        .and_then(|s| validate_statement(&s, AssistSchema::compiled()))
                        .is_err(),
                    "{bad}"
                );
            }
            for n in 0..=9 {
                let parsed = parse_statement(&format!("do({op}, priority={n}))")).unwrap();
                validate_statement(&parsed, AssistSchema::compiled()).unwrap();
            }
        }
    }

    #[test]
    fn measurement_commands_and_aggregates_have_the_same_metric_scope() {
        use centraid_domain::chat::CHAT_HEALTH_METRICS;

        let accepts = |raw: &str| {
            let parsed = parse_statement(raw).expect("measurement statement");
            validate_statement(&parsed, AssistSchema::compiled()).is_ok()
        };
        assert_eq!(CHAT_HEALTH_METRICS.len(), 18);
        for code in CHAT_HEALTH_METRICS {
            let timed = code == "weight_kg";
            let field = if timed { "at" } else { "day" };
            let other = if timed { "day" } else { "at" };
            assert!(accepts(&format!(
                "do(measurement.add(metric={code}, value=72))"
            )));
            assert!(accepts(&format!(
                "do(measurement.add(metric={code}, value=72, {field}=at('today 06:00')))"
            )));
            assert!(!accepts(&format!(
                "do(measurement.add(metric={code}, value=72, {other}=at('today')))"
            )));
            assert_eq!(
                accepts(&format!("do(measurement.clear(metric={code}))")),
                !timed
            );
            for op in ["sum", "min", "max", "avg"] {
                let query = dialect::select_where(
                    &format!("{op}(value)"),
                    "measurement",
                    &format!("metric = '{code}'"),
                );
                let allowed = op != "sum" || !(timed || code.ends_with("_bpm"));
                assert_eq!(accepts(&query), allowed, "{query}");
                assert_eq!(
                    accepts(&dialect::eval_with(&[&query], "$1 + 1")),
                    allowed,
                    "{query}"
                );
            }
        }
        for code in [
            "blood_pressure",
            "glucose_mmol",
            "water_ml",
            "body_fat_pct",
            "spo2_pct",
            "hrv_sdnn_ms",
            "respiratory_rate_bpm",
            "vo2_max",
            "bmi",
            "height_cm",
            "lean_body_mass_kg",
            "body_temp_c",
        ] {
            assert!(!accepts(&format!(
                "do(measurement.add(metric={code}, value=72))"
            )));
            assert!(!accepts(&format!("do(measurement.clear(metric={code}))")));
            assert!(!accepts(&dialect::select_where(
                "*",
                "measurement",
                &format!("metric = '{code}'")
            )));
        }
    }

    #[test]
    fn invented_columns_and_trap_ops_fail_validation() {
        let schema = AssistSchema::compiled();
        for bad in [
            dialect::select_where("*", "measurement", "query = 'christmas'"),
            "do(task.edit(id=ref('dry cleaning'), shift=interval '2 hours'))".to_owned(),
            "do(task.add(title='Call Leo', due=interval '1 hour'))".to_owned(),
            "do(event.add(title='Call Leo', ends=interval '-1 hour'))".to_owned(),
            "do(event.edit(id=ref('Call Leo'), ends=interval '2 days'))".to_owned(),
            "do(txn.add(title='Blue Bottle Coffee', amount=42))".to_owned(),
            "do(reminder.remove(id=ref('dry cleaning')))".to_owned(),
            "do(measurement.add(value=3))".to_owned(),
            "do(measurement.add(metric=steps, value=70, at=at('06:00')))".to_owned(),
            "do(measurement.add(metric=steps, value=70, day=at('today'), at=at('06:00')))"
                .to_owned(),
            "do(measurement.add(metric=steps, value='70'))".to_owned(),
            "do(measurement.add(metric=weight_kg, value=70, at='yesterday'))".to_owned(),
            dialect::select_cols("sum(value)", "measurement"),
            dialect::select_where("avg(value)", "measurement", "metric != 'steps'"),
            dialect::select_where(
                "avg(value)",
                "measurement",
                "metric = 'steps' OR metric = 'weight_kg'",
            ),
            dialect::select_cols("*", "measurement ORDER BY value DESC"),
            "do(measurement.add(metric='weight_kg', value=70))".to_owned(),
            "do(measurement.clear(metric=weight_kg))".to_owned(),
            "do(measurement.add(metric=water_ml, value=250))".to_owned(),
            "do(measurement.add(metric='blood_pressure', value=120))".to_owned(),
            "do(measurement.add(metric=weight_kg, value=70, person_id=ref('Alice')))".to_owned(),
            "do(measurement.add(metric=weight_kg, value=70, day=at('today')))".to_owned(),
            "do(measurement.add(metric=weight_kg, value=70, value2=30))".to_owned(),
            "do(measurement.add(at=at('06:00')))".to_owned(),
            "do(note.edit(id=ref('lisbon'), body='new body'))".to_owned(),
            dialect::select_where("*", "txn", "flow = 'expense'"),
            "do(entity.empty_trash(due_only=true, due_only=true))".to_owned(),
            "do(container.add(title='Tahoe Trip'))".to_owned(),
            "do(person.save_contact_point(id=ref('Maya'), value='maya@example.org'))".to_owned(),
            "do(task.add(rule='FREQ=DAILY'))".to_owned(),
            dialect::eval_expr("$1 + 5"),
            dialect::eval_with(&[&format!("{} * FROM note", dialect::SELECT_KW)], "$1 + 1"),
        ] {
            let parsed = parse_statement(&bad).expect("parses syntactically");
            assert!(
                validate_statement(&parsed, schema).is_err(),
                "expected schema rejection for {bad}"
            );
        }
        for good in [
            "do(task.add(due=at('tomorrow')))",
            "do(txn.add(title='Blue Bottle Coffee', amount=42, flow=out))",
        ] {
            let parsed = parse_statement(good).expect("parses syntactically");
            validate_statement(&parsed, schema)
                .unwrap_or_else(|e| panic!("expected validation ok for {good}: {e}"));
        }
    }

    #[test]
    fn direct_unit_conversion_handles_is_are_and_ignores_vault_questions() {
        let now = crate::turn_eval::resolve_now(Some("2026-12-23T10:00:00"), "UTC");
        let miles = calculation("how many kilometres is 26 miles?").expect("miles expr");
        assert_eq!(
            crate::turn_eval::eval_eval_expr(&miles, &[], &now, false)
                .unwrap()
                .format_human(),
            "41.84 km"
        );
        let km = calculation("how many miles are 10 km?").expect("km expr");
        assert_eq!(
            crate::turn_eval::eval_eval_expr(&km, &[], &now, false)
                .unwrap()
                .format_human(),
            "6.21 mi"
        );
        assert!(calculation("how many photos are in lisbon?").is_none());
    }
}
