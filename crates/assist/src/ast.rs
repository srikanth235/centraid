use std::fmt;

use serde::{Deserialize, Serialize};

use crate::math::DimUnit;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Statement {
    Select(SelectStmt),
    Eval(EvalProgram),
    Do(Vec<DoStep>),
    Open(String),
    More,
    Chat,
    Clarify,
    Undo,
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SelectStmt {
    Table(Box<TableSelect>),
    FreeAt(String),
    ClashesAt(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvalProgram {
    pub bindings: Vec<TableSelect>,
    pub expr: EvalExpr,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum EvalExpr {
    Reg(u8),
    Prev,
    Number(String),
    Percent(String),
    WithUnit {
        value: String,
        unit: DimUnit,
    },
    Today,
    DateOf(String),
    DaysIn(String),
    Weekday(Box<Self>),
    Sqrt(Box<Self>),
    Neg(Box<Self>),
    Binary {
        op: ArithOp,
        left: Box<Self>,
        right: Box<Self>,
    },
    InUnit {
        expr: Box<Self>,
        unit: DimUnit,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ArithOp {
    Add,
    Sub,
    Mul,
    Div,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableSelect {
    pub columns: Vec<SelectItem>,
    pub table: String,
    pub filter: Option<BoolExpr>,
    pub group_by: Option<String>,
    pub order_by: Option<OrderSpec>,
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SelectItem {
    Wildcard,
    Column(String),
    CountStar,
    Agg { func: AggFunc, column: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AggFunc {
    Sum,
    Avg,
    Min,
    Max,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SortDir {
    Asc,
    Desc,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrderSpec {
    pub column: String,
    pub dir: SortDir,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum BoolExpr {
    During(String),
    About(String),
    AboutMatch(u8),
    AboutResult(u8),
    Ref(RefTarget),
    Not(Box<Self>),
    Cmp {
        column: String,
        op: CmpOp,
        value: PredValue,
    },
    IsNull {
        column: String,
        negated: bool,
    },
    And(Box<Self>, Box<Self>),
    Or(Box<Self>, Box<Self>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CmpOp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PredValue {
    Str(String),
    Number(String),
    Bool(bool),
    At(String),
    Ref(RefTarget),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RefTarget {
    Name(String),
    It,
    Step(u8),
    Match(u8),
    Result(u8),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DoStep {
    pub op: String,
    pub args: Vec<(String, DoValue)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Split {
    pub category_id: RefTarget,
    pub amount: String,
    pub flow: Flow,
    pub memo: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Flow {
    In,
    Out,
}

impl Flow {
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::In => "in",
            Self::Out => "out",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DoValue {
    Ref(RefTarget),
    SelectIds(Box<TableSelect>),
    At(String),
    Interval(String),
    Str(String),
    StrList(Vec<String>),
    RefList(Vec<RefTarget>),
    Splits(Vec<Split>),
    Number(String),
    Bool(bool),
    Ident(String),
}

fn fmt_sql_str(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

fn fmt_double_str(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

impl fmt::Display for Statement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Select(s) => write!(f, "{s}"),
            Self::Eval(p) => write!(f, "{p}"),
            Self::Do(steps) => {
                write!(f, "do(")?;
                for (i, step) in steps.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{step}")?;
                }
                write!(f, ")")
            }
            Self::Open(id) => write!(f, "OPEN({})", fmt_double_str(id)),
            Self::More => write!(f, "MORE()"),
            Self::Chat => write!(f, "CHAT()"),
            Self::Clarify => write!(f, "CLARIFY()"),
            Self::Undo => write!(f, "UNDO()"),
            Self::Cancel => write!(f, "CANCEL()"),
        }
    }
}

impl fmt::Display for SelectStmt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Table(t) => write!(f, "{t}"),
            Self::FreeAt(t) => write!(
                f,
                "{} free_at({})",
                centraid_domain::chat_dialect::SELECT_KW,
                fmt_sql_str(t)
            ),
            Self::ClashesAt(t) => write!(
                f,
                "{} clashes_at({})",
                centraid_domain::chat_dialect::SELECT_KW,
                fmt_sql_str(t)
            ),
        }
    }
}

impl fmt::Display for EvalProgram {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (idx, sel) in self.bindings.iter().enumerate() {
            write!(f, "${} = {sel}; ", idx + 1)?;
        }
        write!(
            f,
            "{} {}",
            centraid_domain::chat_dialect::EVAL_KW,
            self.expr
        )
    }
}

impl fmt::Display for EvalExpr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Reg(n) => write!(f, "${n}"),
            Self::Prev => f.write_str("$prev"),
            Self::Number(n) => f.write_str(n),
            Self::Percent(n) => write!(f, "{n}%"),
            Self::WithUnit { value, unit } => write!(f, "{value} {unit}"),
            Self::Today => f.write_str("today()"),
            Self::DateOf(t) => write!(f, "date({})", fmt_sql_str(t)),
            Self::DaysIn(t) => write!(f, "days({})", fmt_sql_str(t)),
            Self::Weekday(inner) => {
                if let Self::DateOf(t) = inner.as_ref() {
                    write!(f, "weekday({})", fmt_sql_str(t))
                } else {
                    write!(f, "weekday({inner})")
                }
            }
            Self::Sqrt(inner) => write!(f, "sqrt({inner})"),
            Self::Neg(inner) => {
                if matches!(inner.as_ref(), Self::Binary { .. } | Self::InUnit { .. }) {
                    write!(f, "-({inner})")
                } else {
                    write!(f, "-{inner}")
                }
            }
            Self::Binary { op, left, right } => {
                let sym = match op {
                    ArithOp::Add => "+",
                    ArithOp::Sub => "-",
                    ArithOp::Mul => "*",
                    ArithOp::Div => "/",
                };
                let wrap = |f: &mut fmt::Formatter<'_>, expr: &Self| {
                    if matches!(expr, Self::Binary { .. } | Self::InUnit { .. }) {
                        write!(f, "({expr})")
                    } else {
                        write!(f, "{expr}")
                    }
                };
                wrap(f, left)?;
                write!(f, " {sym} ")?;
                wrap(f, right)
            }
            Self::InUnit { expr, unit } => {
                if matches!(
                    expr.as_ref(),
                    Self::Binary { .. } | Self::Neg(_) | Self::InUnit { .. }
                ) {
                    write!(f, "({expr}) in {unit}")
                } else {
                    write!(f, "{expr} in {unit}")
                }
            }
        }
    }
}

impl fmt::Display for TableSelect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ", centraid_domain::chat_dialect::SELECT_KW)?;
        for (i, item) in self.columns.iter().enumerate() {
            if i > 0 {
                write!(f, ", ")?;
            }
            write!(f, "{item}")?;
        }
        write!(f, " FROM {}", self.table)?;
        if let Some(cond) = &self.filter {
            write!(f, " WHERE {cond}")?;
        }
        if let Some(g) = &self.group_by {
            write!(f, " GROUP BY {g}")?;
        }
        if let Some(o) = &self.order_by {
            let dir = match o.dir {
                SortDir::Asc => "ASC",
                SortDir::Desc => "DESC",
            };
            write!(f, " ORDER BY {} {dir}", o.column)?;
        }
        if let Some(l) = self.limit {
            write!(f, " LIMIT {l}")?;
        }
        Ok(())
    }
}

impl AggFunc {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Sum => "sum",
            Self::Avg => "avg",
            Self::Min => "min",
            Self::Max => "max",
        }
    }
}

impl SelectItem {
    pub(crate) fn aggregate(&self) -> Option<(&'static str, Option<&str>)> {
        match self {
            Self::CountStar => Some(("count", None)),
            Self::Agg { func, column } => Some((func.name(), Some(column))),
            _ => None,
        }
    }
}

impl fmt::Display for SelectItem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Wildcard => write!(f, "*"),
            Self::Column(c) => f.write_str(c),
            Self::CountStar => write!(f, "count(*)"),
            Self::Agg { func, column } => {
                write!(f, "{}({column})", func.name())
            }
        }
    }
}

fn is_discriminator_column(column: &str) -> bool {
    matches!(column, "kind" | "metric" | "flow" | "status" | "transfer")
}

fn is_redundant_txn_transfer_false(table: &str, expr: &BoolExpr) -> bool {
    table == "txn"
        && matches!(
            expr,
            BoolExpr::Cmp {
                column,
                op: CmpOp::Eq,
                value: PredValue::Bool(false),
            } if column == "transfer"
        )
}

fn conjunct_tier(expr: &BoolExpr) -> u8 {
    match expr {
        BoolExpr::Cmp {
            column,
            op: CmpOp::Eq,
            ..
        } if is_discriminator_column(column) => 0,
        BoolExpr::Ref(_) => 1,
        BoolExpr::Not(inner) if matches!(inner.as_ref(), BoolExpr::Ref(_)) => 1,
        BoolExpr::Cmp {
            column,
            value: PredValue::Ref(_),
            ..
        } if column.ends_with("_id") => 1,
        BoolExpr::About(_) | BoolExpr::AboutMatch(_) | BoolExpr::AboutResult(_) => 2,
        BoolExpr::Not(inner)
            if matches!(
                inner.as_ref(),
                BoolExpr::About(_) | BoolExpr::AboutMatch(_) | BoolExpr::AboutResult(_)
            ) =>
        {
            2
        }
        BoolExpr::During(_) => 4,
        _ => 3,
    }
}

fn flatten_and<'a>(expr: &'a BoolExpr, out: &mut Vec<&'a BoolExpr>) {
    if let BoolExpr::And(lhs, rhs) = expr {
        flatten_and(lhs, out);
        flatten_and(rhs, out);
    } else {
        out.push(expr);
    }
}

fn flatten_or<'a>(expr: &'a BoolExpr, out: &mut Vec<&'a BoolExpr>) {
    if let BoolExpr::Or(lhs, rhs) = expr {
        flatten_or(lhs, out);
        flatten_or(rhs, out);
    } else {
        out.push(expr);
    }
}

fn canonicalize_bool_for_table(table: &str, expr: &BoolExpr, at_top_and: bool) -> Option<BoolExpr> {
    match expr {
        BoolExpr::And(_, _) => {
            let mut raw = Vec::new();
            flatten_and(expr, &mut raw);
            let mut items: Vec<(u8, String, BoolExpr)> = Vec::new();
            for item in raw {
                if at_top_and && is_redundant_txn_transfer_false(table, item) {
                    continue;
                }
                if let Some(canon) = canonicalize_bool_for_table(table, item, at_top_and) {
                    let key = canon.to_string();
                    let tier = conjunct_tier(&canon);
                    if !items.iter().any(|(_, existing, _)| existing == &key) {
                        items.push((tier, key, canon));
                    }
                }
            }
            items.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
            let mut iter = items.into_iter().map(|(_, _, e)| e);
            let first = iter.next()?;
            Some(iter.fold(first, |acc, item| {
                BoolExpr::And(Box::new(acc), Box::new(item))
            }))
        }
        BoolExpr::Or(_, _) => {
            let mut raw = Vec::new();
            flatten_or(expr, &mut raw);
            let mut branches: Vec<(String, BoolExpr)> = Vec::new();
            for branch in raw {
                if let Some(canon) = canonicalize_bool_for_table(table, branch, false) {
                    let key = canon.to_string();
                    if !branches.iter().any(|(existing, _)| existing == &key) {
                        branches.push((key, canon));
                    }
                }
            }
            branches.sort_by(|a, b| a.0.cmp(&b.0));
            let mut iter = branches.into_iter().map(|(_, e)| e);
            let first = iter.next()?;
            Some(iter.fold(first, |acc, branch| {
                BoolExpr::Or(Box::new(acc), Box::new(branch))
            }))
        }
        BoolExpr::Not(inner) => {
            canonicalize_bool_for_table(table, inner, false).map(|c| BoolExpr::Not(Box::new(c)))
        }
        other => {
            if at_top_and && is_redundant_txn_transfer_false(table, other) {
                None
            } else {
                Some(other.clone())
            }
        }
    }
}

impl BoolExpr {
    #[must_use]
    pub fn canonicalize_for_table(&self, table: &str) -> Option<Self> {
        canonicalize_bool_for_table(table, self, true)
    }
}

impl TableSelect {
    #[must_use]
    pub fn canonicalize(&self) -> Self {
        let mut out = self.clone();
        out.filter = self
            .filter
            .as_ref()
            .and_then(|f| f.canonicalize_for_table(&self.table));
        out
    }
}

impl SelectStmt {
    #[must_use]
    pub fn canonicalize(&self) -> Self {
        match self {
            Self::Table(t) => Self::Table(Box::new(t.canonicalize())),
            other => other.clone(),
        }
    }
}

impl EvalProgram {
    #[must_use]
    pub fn canonicalize(&self) -> Self {
        Self {
            bindings: self
                .bindings
                .iter()
                .map(TableSelect::canonicalize)
                .collect(),
            expr: self.expr.clone(),
        }
    }
}

impl Statement {
    #[must_use]
    pub fn canonicalize(&self) -> Self {
        match self {
            Self::Select(s) => Self::Select(s.canonicalize()),
            Self::Eval(p) => Self::Eval(p.canonicalize()),
            Self::Do(steps) => Self::Do(
                steps
                    .iter()
                    .map(|step| DoStep {
                        op: step.op.clone(),
                        args: step
                            .args
                            .iter()
                            .map(|(k, v)| {
                                let nv = match v {
                                    DoValue::SelectIds(sel) => {
                                        DoValue::SelectIds(Box::new(sel.canonicalize()))
                                    }
                                    other => other.clone(),
                                };
                                (k.clone(), nv)
                            })
                            .collect(),
                    })
                    .collect(),
            ),
            other => other.clone(),
        }
    }
}

fn fmt_bool_expr(
    f: &mut fmt::Formatter<'_>,
    expr: &BoolExpr,
    wrap_or: bool,
    wrap_and: bool,
) -> fmt::Result {
    match expr {
        BoolExpr::During(t) => write!(f, "during({})", fmt_sql_str(t)),
        BoolExpr::About(m) => write!(f, "about({})", fmt_sql_str(m)),
        BoolExpr::AboutMatch(n) => write!(f, "about(@m{n})"),
        BoolExpr::AboutResult(n) => write!(f, "about(@r{n})"),
        BoolExpr::Ref(r) => write!(f, "{r}"),
        BoolExpr::Not(inner) => {
            f.write_str("NOT ")?;
            fmt_bool_expr(f, inner, true, true)
        }
        BoolExpr::Cmp { column, op, value } => {
            let sym = match op {
                CmpOp::Eq => "=",
                CmpOp::Ne => "!=",
                CmpOp::Lt => "<",
                CmpOp::Le => "<=",
                CmpOp::Gt => ">",
                CmpOp::Ge => ">=",
            };
            write!(f, "{column} {sym} {value}")
        }
        BoolExpr::IsNull { column, negated } => {
            if *negated {
                write!(f, "{column} IS NOT NULL")
            } else {
                write!(f, "{column} IS NULL")
            }
        }
        BoolExpr::And(a, b) => {
            if wrap_and {
                f.write_str("(")?;
            }
            fmt_bool_expr(f, a, true, false)?;
            f.write_str(" AND ")?;
            fmt_bool_expr(f, b, true, false)?;
            if wrap_and {
                f.write_str(")")?;
            }
            Ok(())
        }
        BoolExpr::Or(a, b) => {
            if wrap_or {
                f.write_str("(")?;
            }
            fmt_bool_expr(f, a, false, false)?;
            f.write_str(" OR ")?;
            fmt_bool_expr(f, b, false, false)?;
            if wrap_or {
                f.write_str(")")?;
            }
            Ok(())
        }
    }
}

impl fmt::Display for BoolExpr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt_bool_expr(f, self, false, false)
    }
}

impl fmt::Display for PredValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Str(s) => f.write_str(&fmt_sql_str(s)),
            Self::Number(n) => f.write_str(n),
            Self::Bool(b) => write!(f, "{b}"),
            Self::At(t) => write!(f, "at({})", fmt_sql_str(t)),
            Self::Ref(r) => write!(f, "{r}"),
        }
    }
}

impl fmt::Display for RefTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Name(s) => write!(f, "ref({})", fmt_sql_str(s)),
            Self::It => write!(f, "ref(it)"),
            Self::Step(n) => write!(f, "${n}"),
            Self::Match(n) => write!(f, "ref(@m{n})"),
            Self::Result(n) => write!(f, "ref(@r{n})"),
        }
    }
}

impl fmt::Display for DoStep {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}(", self.op)?;
        for (i, (k, v)) in self.args.iter().enumerate() {
            if i > 0 {
                write!(f, ", ")?;
            }
            write!(f, "{k}={v}")?;
        }
        write!(f, ")")
    }
}

impl fmt::Display for Split {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{{category_id={}, amount={}, flow={}",
            self.category_id,
            self.amount,
            self.flow.code()
        )?;
        if let Some(memo) = &self.memo {
            write!(f, ", memo={}", fmt_sql_str(memo))?;
        }
        write!(f, "}}")
    }
}

fn list(f: &mut fmt::Formatter<'_>, items: impl Iterator<Item = impl fmt::Display>) -> fmt::Result {
    write!(f, "[")?;
    for (i, item) in items.enumerate() {
        if i != 0 {
            write!(f, ", ")?;
        }
        write!(f, "{item}")?;
    }
    write!(f, "]")
}

impl fmt::Display for DoValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Ref(r) => write!(f, "{r}"),
            Self::SelectIds(sel) => write!(f, "({sel})"),
            Self::At(t) => write!(f, "at({})", fmt_sql_str(t)),
            Self::Interval(iv) => write!(f, "interval {}", fmt_sql_str(iv)),
            Self::Str(s) => f.write_str(&fmt_sql_str(s)),
            Self::StrList(items) => list(f, items.iter().map(|s| fmt_sql_str(s))),
            Self::RefList(items) => list(f, items.iter()),
            Self::Splits(items) => list(f, items.iter()),
            Self::Number(n) => f.write_str(n),
            Self::Bool(b) => write!(f, "{b}"),
            Self::Ident(s) => f.write_str(s),
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::parse::parse_statement;

    #[test]
    fn canonicalize_orders_conjuncts_is_idempotent_and_elides_transfer_false_only_on_txn() {
        let raw = parse_statement(&centraid_domain::chat_dialect::select_where(
            "sum(amount)",
            "txn",
            "during('last month') AND about('groceries') AND transfer = false AND flow = 'out'",
        ))
        .unwrap();
        let once = raw.canonicalize();
        let twice = once.canonicalize();
        assert_eq!(once, twice);
        assert_eq!(
            once.to_string(),
            centraid_domain::chat_dialect::select_where(
                "sum(amount)",
                "txn",
                "flow = 'out' AND about('groceries') AND during('last month')",
            )
        );

        let keep_true = parse_statement(&centraid_domain::chat_dialect::select_where(
            "*",
            "txn",
            "during('last month') AND transfer = true",
        ))
        .unwrap()
        .canonicalize();
        assert_eq!(
            keep_true.to_string(),
            centraid_domain::chat_dialect::select_where(
                "*",
                "txn",
                "transfer = true AND during('last month')",
            )
        );

        let or_stmt = parse_statement(&centraid_domain::chat_dialect::select_where(
            "*",
            "txn",
            "during('last month') AND (about('fuel') OR about('groceries')) AND flow = 'out'",
        ))
        .unwrap()
        .canonicalize();
        assert_eq!(
            or_stmt.to_string(),
            centraid_domain::chat_dialect::select_where(
                "*",
                "txn",
                "flow = 'out' AND (about('fuel') OR about('groceries')) AND during('last month')",
            )
        );

        let only_false = parse_statement(&centraid_domain::chat_dialect::select_where(
            "*",
            "txn",
            "transfer = false",
        ))
        .unwrap()
        .canonicalize();
        assert_eq!(
            only_false.to_string(),
            centraid_domain::chat_dialect::select_cols("*", "txn")
        );

        let reordered_or = parse_statement(&centraid_domain::chat_dialect::select_where(
            "*",
            "txn",
            "transfer = false OR about('rent')",
        ))
        .unwrap()
        .canonicalize();
        assert_eq!(
            reordered_or.to_string(),
            centraid_domain::chat_dialect::select_where(
                "*",
                "txn",
                "about('rent') OR transfer = false",
            )
        );
    }
}
