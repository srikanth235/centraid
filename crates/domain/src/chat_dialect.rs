pub const SELECT_KW: &str = "SELECT";
pub const SELECT_PREFIX: &str = "SELECT ";
pub const SUBQUERY_ID_PREFIX: &str = "(SELECT id FROM ";
pub const EVAL_KW: &str = "EVAL";
pub const EVAL_PREFIX: &str = "EVAL ";

pub const READS_SYNTAX_GUIDE: &str = "READS: SELECT cols|count(*)|sum|avg|min|max(col) FROM tbl [WHERE ...] [GROUP BY col] [ORDER BY col [ASC|DESC]] [LIMIT n] | SELECT free_at|clashes_at(t); IS [NOT] NULL";
pub const SCALAR_SYNTAX_GUIDE: &str = "CALC: [$1 = SELECT agg|date_col FROM tbl ...; [$2 = ...;]] EVAL expr (+ - * / %, n unit, expr in unit, today(), date(t), days(t), weekday(d))";
pub const WRITES_SYNTAX_GUIDE: &str = "WRITES: do(op(k=v, ...), ...) up to 3 steps ($1/$2 refs, id=(SELECT id FROM ...), at(t), shift=interval 'N units').";

#[must_use]
pub fn select_cols(cols: &str, table: &str) -> String {
    format!("SELECT {cols} FROM {table}")
}

#[must_use]
pub fn select_where(cols: &str, table: &str, filter: &str) -> String {
    format!("SELECT {cols} FROM {table} WHERE {filter}")
}

#[must_use]
pub fn select_clause(table: &str, rest: &str) -> String {
    format!("SELECT {rest} FROM {table}")
}

#[must_use]
pub fn select_scalar(expr: &str) -> String {
    format!("SELECT {expr}")
}

#[must_use]
pub fn eval_expr(expr: &str) -> String {
    format!("EVAL {expr}")
}

#[must_use]
pub fn eval_with(bindings: &[&str], expr: &str) -> String {
    if bindings.is_empty() {
        eval_expr(expr)
    } else {
        let mut out = String::new();
        for (idx, b) in bindings.iter().enumerate() {
            out.push_str(&format!("${} = {b}; ", idx + 1));
        }
        out.push_str(&format!("EVAL {expr}"));
        out
    }
}

#[must_use]
pub fn subquery_ids(table: &str, filter: Option<&str>) -> String {
    match filter {
        Some(f) if !f.is_empty() => format!("(SELECT id FROM {table} WHERE {f})"),
        _ => format!("(SELECT id FROM {table})"),
    }
}
