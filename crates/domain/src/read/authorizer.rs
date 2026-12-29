//! THE SQLITE AUTHORIZER every read is prepared under (app-plane §2).
//!
//! SQLite resolves every table a statement touches when it prepares, through views, CTEs and
//! subqueries alike, so nothing here parses SQL and nothing slips by in a spelling a parser
//! missed. The policy:
//!
//! - **Read-only.** A `SELECT` and the reading of columns and functions; every other action
//!   (a write, a pragma, an attach, a transaction) is refused.
//! - **A function allowlist.** Pure functions of their arguments; no clock, no randomness, no
//!   extension loading.
//! - **Sealed columns denied for every module**, Locker's included: only `core::locker` reads
//!   them, through the vault, never through a read.
//! - **`reads ∪ across` enforced.** A table outside the declaration is refused at prepare.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use rusqlite::hooks::{AuthAction, AuthContext, Authorization};

use super::ReadDecl;

/// Columns no read may touch. `(table, column)`.
pub const SEALED: &[(&str, &str)] = &[
    ("locker_item_field", "value_sealed"),
    ("locker_item_field", "value_blob"),
    ("locker_item_passkey", "private_key"),
    ("pdf_signature", "sealed"),
];

/// The functions a read may call: deterministic, and none that reads a clock or a file.
pub const FUNCTIONS: &[&str] = &[
    "abs",
    "avg",
    "char",
    "coalesce",
    "count",
    "date",
    "datetime",
    "glob",
    "group_concat",
    "ifnull",
    "iif",
    "instr",
    "length",
    "like",
    "likely",
    "lower",
    "ltrim",
    "max",
    "min",
    "nullif",
    "printf",
    "replace",
    "round",
    "rtrim",
    "substr",
    "substring",
    "sum",
    "strftime",
    "time",
    "total",
    "trim",
    "typeof",
    "unlikely",
    "upper",
];

/// A time function is deterministic only when its time-value is. SQLite's authorizer reports the
/// function name but not its arguments, so reject clock-bearing SQL before preparing it. A Day
/// parameter is validated as an ISO civil day by the read door; arbitrary text and omitted time
/// values can be SQLite's implicit `now` and are refused.
pub fn clock_source(read: &ReadDecl) -> Option<String> {
    let Some(cleaned) = without_comments(read.sql) else {
        return Some("has an unterminated comment around a clock source".to_owned());
    };
    let sql = cleaned.as_str();
    for name in ["date", "datetime", "time", "strftime"] {
        let mut seek = 0;
        while let Some(relative) = sql[seek..].to_ascii_lowercase().find(name) {
            let start = seek + relative;
            let before = sql[..start].chars().next_back();
            let after_name = start + name.len();
            let after = sql[after_name..].chars().next();
            if before.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
                || after.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
            {
                seek = after_name;
                continue;
            }
            let open = sql[after_name..]
                .char_indices()
                .find(|(_, c)| !c.is_whitespace())
                .map(|(offset, c)| (after_name + offset, c));
            let Some((open, '(')) = open else {
                seek = after_name;
                continue;
            };
            let Some(arguments) = arguments(sql, open) else {
                return Some(format!("has an invalid `{name}` call"));
            };
            let time_value = if name == "strftime" {
                arguments.get(1)
            } else {
                arguments.first()
            };
            let Some(time_value) = time_value else {
                return Some(format!("calls `{name}` without a fixed time-value"));
            };
            let value = time_value.trim();
            let direct_day_param = value.strip_prefix(':').is_some_and(|param_name| {
                !param_name.is_empty()
                    && param_name
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
                    && read
                        .params
                        .iter()
                        .any(|param| param.name == param_name && param.ty == super::ParamTy::Day)
            });
            let fixed_literal = sql_string_literal(value).is_some();
            let now_literal = sql_string_literal(value)
                .is_some_and(|literal| literal.trim().eq_ignore_ascii_case("now"));
            let invalid_modifier = arguments.iter().skip(1).any(|argument| {
                if let Some(literal) = sql_string_literal(argument.trim()) {
                    return matches!(
                        literal.trim().to_ascii_lowercase().as_str(),
                        "localtime" | "utc" | "now"
                    );
                }
                !day_offset_expression(argument, read)
            });
            let validated_day_column = value.eq_ignore_ascii_case("h.posted_on")
                && ((read.name == "money.match_proposals"
                    && sql == crate::apps::money::MATCH_PROPOSALS.decl.sql)
                    || (read.name == "money.match_proposal_count"
                        && sql == crate::apps::money::MATCH_PROPOSAL_COUNT.decl.sql)
                    || (read.name == "money.match_candidates"
                        && sql == crate::apps::money::MATCH_CANDIDATES.decl.sql));
            if (!direct_day_param && !fixed_literal && !validated_day_column)
                || now_literal
                || invalid_modifier
            {
                return Some(format!("calls `{name}` with a clock-dependent time-value"));
            }
            seek = open + 1;
        }
    }
    None
}

/// A deterministic `+/- :integer days` modifier, used with validated civil-day inputs. This is
/// deliberately a tiny grammar for the registered money-match projection, not a SQL parser.
fn day_offset_expression(argument: &str, read: &ReadDecl) -> bool {
    let parts: Vec<_> = argument.split("||").map(str::trim).collect();
    if parts.len() != 3 {
        return false;
    }
    let Some(sign) = sql_string_literal(parts[0]) else {
        return false;
    };
    let Some(unit) = sql_string_literal(parts[2]) else {
        return false;
    };
    if !matches!(sign.as_str(), "+" | "-") || !matches!(unit.trim(), "day" | "days") {
        return false;
    }
    let Some(name) = parts[1].strip_prefix(':') else {
        return false;
    };
    read.params
        .iter()
        .any(|param| param.name == name && param.ty == super::ParamTy::Int)
}

/// Remove SQL comments while retaining quoted strings verbatim. The clock-source check is
/// intentionally conservative: comments cannot hide a clock token or turn an expression into
/// an apparently fixed time value.
fn without_comments(sql: &str) -> Option<String> {
    let bytes = sql.as_bytes();
    let mut out = String::with_capacity(sql.len());
    let mut at = 0;
    let mut quote = None;
    while at < bytes.len() {
        let byte = bytes[at];
        if let Some(delimiter) = quote {
            out.push(char::from(byte));
            if byte == delimiter {
                if bytes.get(at + 1) == Some(&delimiter) {
                    out.push(char::from(bytes[at + 1]));
                    at += 2;
                    continue;
                }
                quote = None;
            }
            at += 1;
            continue;
        }
        match byte {
            b'\'' | b'"' | b'`' => {
                quote = Some(byte);
                out.push(char::from(byte));
                at += 1;
            }
            b'[' => {
                quote = Some(b']');
                out.push('[');
                at += 1;
            }
            b'-' if bytes.get(at + 1) == Some(&b'-') => {
                while at < bytes.len() && bytes[at] != b'\n' {
                    at += 1;
                }
                out.push(' ');
            }
            b'/' if bytes.get(at + 1) == Some(&b'*') => {
                let end = sql[at + 2..].find("*/")?;
                at += end + 4;
                out.push(' ');
            }
            _ if byte.is_ascii() => {
                out.push(char::from(byte));
                at += 1;
            }
            _ => {
                let character = sql[at..].chars().next()?;
                out.push(character);
                at += character.len_utf8();
            }
        }
    }
    quote.is_none().then_some(out)
}

/// Return the contents only for one complete SQL string literal; an expression, column, or
/// nested function is never treated as a fixed time source.
fn sql_string_literal(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    let delimiter = *bytes.first()?;
    if !matches!(delimiter, b'\'' | b'"') || bytes.last() != Some(&delimiter) || bytes.len() < 2 {
        return None;
    }
    let mut out = String::new();
    let mut at = 1;
    while at + 1 < bytes.len() {
        if bytes[at] == delimiter {
            if bytes.get(at + 1) != Some(&delimiter) || at + 2 > bytes.len() - 1 {
                return None;
            }
            out.push(char::from(delimiter));
            at += 2;
        } else if bytes[at].is_ascii() {
            out.push(char::from(bytes[at]));
            at += 1;
        } else {
            let character = value[at..].chars().next()?;
            out.push(character);
            at += character.len_utf8();
        }
    }
    (at == bytes.len() - 1).then_some(out)
}

fn arguments(sql: &str, open: usize) -> Option<Vec<&str>> {
    let mut args = Vec::new();
    let mut start = open + 1;
    let mut depth = 0usize;
    let mut quote = None;
    let bytes = sql.as_bytes();
    let mut at = start;
    while at < bytes.len() {
        let byte = bytes[at];
        if let Some(delimiter) = quote {
            if byte == delimiter {
                if bytes.get(at + 1) == Some(&delimiter) {
                    at += 2;
                    continue;
                }
                quote = None;
            }
            at += 1;
            continue;
        }
        match byte {
            b'\'' | b'"' | b'`' => quote = Some(byte),
            b'[' => quote = Some(b']'),
            b'(' => depth += 1,
            b')' if depth == 0 => {
                let arg = sql[start..at].trim();
                if !arg.is_empty() {
                    args.push(arg);
                }
                return Some(args);
            }
            b')' => depth -= 1,
            b',' if depth == 0 => {
                args.push(sql[start..at].trim());
                start = at + 1;
            }
            _ => {}
        }
        at += 1;
    }
    None
}

/// What the authorizer saw while one statement prepared.
#[derive(Debug, Default, Clone)]
pub struct Seen {
    /// The tables the statement touches, as SQLite resolved them.
    pub tables: BTreeSet<String>,
    /// The first thing it refused, as a clause.
    pub refusal: Option<String>,
}

/// A policy for one read, and the record it fills in.
#[derive(Debug, Clone)]
pub struct Policy {
    allowed: Arc<BTreeSet<String>>,
    seen: Arc<Mutex<Seen>>,
}

impl Policy {
    /// The policy for `read`: the tables of `reads ∪ across`.
    #[must_use]
    pub fn of(read: &ReadDecl) -> Self {
        Self {
            allowed: Arc::new(
                read.tables()
                    .filter(|table| {
                        *table != "cycle_day"
                            || [
                                crate::apps::health::cycle::DAYS.decl,
                                crate::apps::health::cycle::PERIODS.decl,
                                crate::apps::health::TRASH_NAMES.decl,
                                crate::apps::health::TRASHED_NAME.decl,
                            ]
                            .iter()
                            .any(|allowed| allowed.name == read.name && allowed.sql == read.sql)
                    })
                    .map(str::to_owned)
                    .collect(),
            ),
            seen: Arc::default(),
        }
    }

    /// What was seen so far.
    #[must_use]
    pub fn seen(&self) -> Seen {
        self.seen
            .lock()
            .map(|seen| seen.clone())
            .unwrap_or_default()
    }

    /// Judge one action SQLite asks about while it prepares.
    pub fn judge(&self, context: AuthContext<'_>) -> Authorization {
        let refusal = match context.action {
            AuthAction::Select | AuthAction::Recursive => None,
            AuthAction::Function { function_name } => {
                let name = function_name.to_ascii_lowercase();
                (!FUNCTIONS.contains(&name.as_str()))
                    .then(|| format!("calls `{function_name}`, which no read may"))
            }
            AuthAction::Read {
                table_name,
                column_name,
            } => {
                if let Ok(mut seen) = self.seen.lock() {
                    seen.tables.insert(table_name.to_owned());
                }
                if SEALED
                    .iter()
                    .any(|(table, column)| *table == table_name && *column == column_name)
                {
                    Some(format!(
                        "reads the sealed column `{table_name}.{column_name}`, which no read may"
                    ))
                } else if !self.allowed.contains(table_name) {
                    Some(format!(
                        "reads `{table_name}`, which its declaration does not name"
                    ))
                } else {
                    None
                }
            }
            other => Some(format!("asks for {other:?}, and a read only selects")),
        };
        match refusal {
            None => Authorization::Allow,
            Some(why) => {
                if let Ok(mut seen) = self.seen.lock() {
                    seen.refusal.get_or_insert(why);
                }
                Authorization::Deny
            }
        }
    }
}
