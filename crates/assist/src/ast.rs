use std::fmt;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Statement {
    Select(SelectStmt),
    Do(Vec<DoStep>),
    Open(String),
    More,
    Chat,
    Undo,
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SelectStmt {
    Scalar(ScalarExpr),
    Table(Box<TableSelect>),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScalarExpr {
    Percent {
        part: Box<ArithExpr>,
        whole: Box<ArithExpr>,
    },
    Weekday(String),
    FreeAt(String),
    Arith(ArithExpr),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ArithExpr {
    Number(String),
    PercentOf {
        part: Box<Self>,
        whole: Box<Self>,
    },
    Binary {
        op: ArithOp,
        left: Box<Self>,
        right: Box<Self>,
    },
    Neg(Box<Self>),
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
    Ref(RefTarget),
    Cmp {
        column: String,
        op: CmpOp,
        value: PredValue,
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
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DoStep {
    pub op: String,
    pub args: Vec<(String, DoValue)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DoValue {
    Ref(RefTarget),
    SelectIds(Box<TableSelect>),
    At(String),
    Interval(String),
    Str(String),
    StrList(Vec<String>),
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
            Self::Undo => write!(f, "UNDO()"),
            Self::Cancel => write!(f, "CANCEL()"),
        }
    }
}

impl fmt::Display for SelectStmt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Scalar(e) => write!(f, "{} {e}", centraid_domain::chat_dialect::SELECT_KW),
            Self::Table(t) => write!(f, "{t}"),
        }
    }
}

impl fmt::Display for ScalarExpr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Percent { part, whole } => write!(f, "percent({part}, {whole})"),
            Self::Weekday(t) => write!(f, "weekday({})", fmt_sql_str(t)),
            Self::FreeAt(t) => write!(f, "free_at({})", fmt_sql_str(t)),
            Self::Arith(a) => write!(f, "{a}"),
        }
    }
}

impl fmt::Display for ArithExpr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Number(n) => f.write_str(n),
            Self::PercentOf { part, whole } => write!(f, "percent({part}, {whole})"),
            Self::Neg(inner) => write!(f, "-({inner})"),
            Self::Binary { op, left, right } => {
                let sym = match op {
                    ArithOp::Add => "+",
                    ArithOp::Sub => "-",
                    ArithOp::Mul => "*",
                    ArithOp::Div => "/",
                };
                let operand = |f: &mut fmt::Formatter<'_>, expr: &Self| {
                    if matches!(expr, Self::Binary { .. }) {
                        write!(f, "({expr})")
                    } else {
                        write!(f, "{expr}")
                    }
                };
                operand(f, left)?;
                write!(f, " {sym} ")?;
                operand(f, right)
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

impl fmt::Display for SelectItem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Wildcard => write!(f, "*"),
            Self::Column(c) => f.write_str(c),
            Self::CountStar => write!(f, "count(*)"),
            Self::Agg { func, column } => {
                let fname = match func {
                    AggFunc::Sum => "sum",
                    AggFunc::Avg => "avg",
                    AggFunc::Min => "min",
                    AggFunc::Max => "max",
                };
                write!(f, "{fname}({column})")
            }
        }
    }
}

impl fmt::Display for BoolExpr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::During(t) => write!(f, "during({})", fmt_sql_str(t)),
            Self::About(m) => write!(f, "about({})", fmt_sql_str(m)),
            Self::Ref(r) => write!(f, "{r}"),
            Self::Cmp { column, op, value } => {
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
            Self::And(a, b) => write!(f, "({a} AND {b})"),
            Self::Or(a, b) => write!(f, "({a} OR {b})"),
        }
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

impl fmt::Display for DoValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Ref(r) => write!(f, "{r}"),
            Self::SelectIds(sel) => write!(f, "({sel})"),
            Self::At(t) => write!(f, "at({})", fmt_sql_str(t)),
            Self::Interval(iv) => write!(f, "interval {}", fmt_sql_str(iv)),
            Self::Str(s) => f.write_str(&fmt_sql_str(s)),
            Self::StrList(items) => {
                write!(f, "[")?;
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    f.write_str(&fmt_sql_str(item))?;
                }
                write!(f, "]")
            }
            Self::Number(n) => f.write_str(n),
            Self::Bool(b) => write!(f, "{b}"),
            Self::Ident(s) => f.write_str(s),
        }
    }
}
