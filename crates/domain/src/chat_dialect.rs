pub const SELECT_KW: &str = "SELECT";
pub const SELECT_PREFIX: &str = "SELECT ";
pub const SUBQUERY_ID_PREFIX: &str = "(SELECT id FROM ";

pub const READS_SYNTAX_GUIDE: &str = "READS: SELECT cols|count(*)|sum|avg|min|max(col) FROM table [WHERE ...] [GROUP BY col] [ORDER BY col [ASC|DESC]] [LIMIT n]";
pub const SCALAR_SYNTAX_GUIDE: &str =
    "SCALAR: SELECT percent(a, b) | SELECT <math> | SELECT weekday(t) | SELECT free_at(t)";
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
pub fn subquery_ids(table: &str, filter: Option<&str>) -> String {
    match filter {
        Some(f) if !f.is_empty() => format!("(SELECT id FROM {table} WHERE {f})"),
        _ => format!("(SELECT id FROM {table})"),
    }
}
