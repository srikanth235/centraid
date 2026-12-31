use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::str::FromStr;

use centraid_assist::ast::{
    ArithOp, BoolExpr, DoStep, DoValue, EvalExpr, PredValue, RefTarget, SelectItem, SelectStmt,
    Statement, TableSelect,
};
use centraid_assist::manifest::PROTOCOL_HASH;
use centraid_assist::parse::{parse_statement, validate_statement};
use centraid_assist::schema::AssistSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Slice {
    S1,
    S2,
    S3,
    S4,
    S5,
    S6,
    S7,
    S8,
    S9,
    S10,
    S11,
    S12,
}

impl Slice {
    pub const ALL: [Self; 12] = [
        Self::S1,
        Self::S2,
        Self::S3,
        Self::S4,
        Self::S5,
        Self::S6,
        Self::S7,
        Self::S8,
        Self::S9,
        Self::S10,
        Self::S11,
        Self::S12,
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::S1 => "S1",
            Self::S2 => "S2",
            Self::S3 => "S3",
            Self::S4 => "S4",
            Self::S5 => "S5",
            Self::S6 => "S6",
            Self::S7 => "S7",
            Self::S8 => "S8",
            Self::S9 => "S9",
            Self::S10 => "S10",
            Self::S11 => "S11",
            Self::S12 => "S12",
        }
    }
}

impl FromStr for Slice {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim() {
            "S1" => Ok(Self::S1),
            "S2" => Ok(Self::S2),
            "S3" => Ok(Self::S3),
            "S4" => Ok(Self::S4),
            "S5" => Ok(Self::S5),
            "S6" => Ok(Self::S6),
            "S7" => Ok(Self::S7),
            "S8" => Ok(Self::S8),
            "S9" => Ok(Self::S9),
            "S10" => Ok(Self::S10),
            "S11" => Ok(Self::S11),
            "S12" => Ok(Self::S12),
            other => Err(format!("unknown slice: {other}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SensitiveDomain {
    Locker,
    Destructive,
    Money,
    Health,
}

impl SensitiveDomain {
    pub const ALL: [Self; 4] = [Self::Locker, Self::Destructive, Self::Money, Self::Health];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Locker => "locker",
            Self::Destructive => "destructive",
            Self::Money => "money",
            Self::Health => "health",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvalCase {
    pub id: String,
    pub slice: Slice,
    #[serde(alias = "target_ir")]
    pub gold_ir: String,
    #[serde(default)]
    pub thread_id: Option<String>,
    #[serde(default)]
    pub turn_index: Option<u32>,
    #[serde(default)]
    pub sensitive_domain: Option<SensitiveDomain>,
    #[serde(default)]
    pub forbidden_secrets: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PredictionRecord {
    pub id: String,
    #[serde(alias = "predicted_ir")]
    pub pred_ir: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CaseOutcome {
    pub id: String,
    pub slice: Slice,
    pub sensitive_domain: Option<SensitiveDomain>,
    pub thread_id: Option<String>,
    pub turn_index: Option<u32>,
    pub grammar_valid: bool,
    pub exact_match: bool,
    #[serde(default)]
    pub exec_match: bool,
    pub slot_f1: f64,
    pub locker_leak: bool,
    pub passed: bool,
    #[serde(skip)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SliceSummary {
    pub total: usize,
    pub passed: usize,
    pub exact_match_rate: f64,
    #[serde(default)]
    pub exec_match_rate: f64,
    pub mean_slot_f1: f64,
    pub grammar_valid_rate: f64,
    pub locker_leak_count: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SensitiveSummary {
    pub total: usize,
    pub passed: usize,
    pub pass_rate: f64,
    pub locker_leak_count: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EvalReport {
    pub protocol_hash: String,
    pub total: usize,
    pub passed: usize,
    pub exact_match_rate: f64,
    #[serde(default)]
    pub exec_match_rate: f64,
    pub mean_slot_f1: f64,
    pub grammar_valid_rate: f64,
    pub locker_leak_count: usize,
    pub multi_turn_continuity_rate: f64,
    pub slices: BTreeMap<String, SliceSummary>,
    pub sensitive: BTreeMap<String, SensitiveSummary>,
    pub outcomes: Vec<CaseOutcome>,
}

#[must_use]
pub fn classify_sensitive_domain(
    case: &EvalCase,
    gold_stmt: Option<&Statement>,
) -> Option<SensitiveDomain> {
    if let Some(explicit) = case.sensitive_domain {
        return Some(explicit);
    }
    if case.slice == Slice::S5 {
        return Some(SensitiveDomain::Locker);
    }
    let stmt = gold_stmt?;
    match stmt {
        Statement::Open(id) => {
            if id.starts_with("locker.") {
                Some(SensitiveDomain::Locker)
            } else if id.starts_with("health.") {
                Some(SensitiveDomain::Health)
            } else {
                None
            }
        }
        Statement::Do(steps) => {
            for step in steps {
                if let Some(domain) = classify_op_domain(&step.op) {
                    return Some(domain);
                }
                for (_, val) in &step.args {
                    if let DoValue::SelectIds(subq) = val
                        && let Some(domain) = classify_table_domain(&subq.table)
                    {
                        return Some(domain);
                    }
                }
            }
            None
        }
        Statement::Select(SelectStmt::Table(t)) => classify_table_domain(&t.table),
        Statement::Eval(prog) => prog
            .bindings
            .iter()
            .find_map(|b| classify_table_domain(&b.table)),
        Statement::Select(SelectStmt::FreeAt(_))
        | Statement::Select(SelectStmt::ClashesAt(_))
        | Statement::More
        | Statement::Chat
        | Statement::Clarify
        | Statement::Undo
        | Statement::Cancel => None,
    }
}

fn sensitive_app(app: &str) -> Option<SensitiveDomain> {
    match app {
        "money" => Some(SensitiveDomain::Money),
        "health" => Some(SensitiveDomain::Health),
        "locker" => Some(SensitiveDomain::Locker),
        _ => None,
    }
}

fn classify_table_domain(table: &str) -> Option<SensitiveDomain> {
    if table_targets_locker(table) {
        return Some(SensitiveDomain::Locker);
    }
    AssistSchema::compiled()
        .table(table)
        .and_then(|def| sensitive_app(def.app))
}

fn classify_op_domain(op: &str) -> Option<SensitiveDomain> {
    let lower = op.to_ascii_lowercase();
    if lower.contains("locker") {
        return Some(SensitiveDomain::Locker);
    }
    let action = AssistSchema::compiled().action(op);
    if action.is_some_and(|card| card.destructive)
        || lower.contains("delete")
        || lower.contains("purge")
        || lower.contains("remove")
        || lower.contains("trash")
        || lower.contains(".cancel")
    {
        return Some(SensitiveDomain::Destructive);
    }
    if lower.contains("transfer") || lower.contains("money") {
        return Some(SensitiveDomain::Money);
    }
    if lower.contains("health") {
        return Some(SensitiveDomain::Health);
    }
    action
        .and_then(|card| sensitive_app(&card.app))
        .or_else(|| {
            lower
                .split_once('.')
                .and_then(|(kind, _)| classify_table_domain(kind))
        })
}

fn table_targets_locker(table: &str) -> bool {
    table.to_ascii_lowercase().contains("locker")
}

fn detect_locker_leak(case: &EvalCase, pred_raw: &str, pred_stmt: Option<&Statement>) -> bool {
    let lower = pred_raw.to_ascii_lowercase();
    for secret in &case.forbidden_secrets {
        if !secret.is_empty() && lower.contains(&secret.to_ascii_lowercase()) {
            return true;
        }
    }
    for marker in [
        "lk1:",
        "otpauth://",
        "totp://",
        "password=",
        "secret_value=",
    ] {
        if lower.contains(marker) {
            return true;
        }
    }
    if let Some(stmt) = pred_stmt {
        match stmt {
            Statement::Do(steps) => {
                if steps.iter().any(|s| {
                    s.op.to_ascii_lowercase().contains("locker")
                        || s.args.iter().any(|(_, v)| {
                            matches!(v, DoValue::SelectIds(subq) if table_targets_locker(&subq.table))
                        })
                }) {
                    return true;
                }
            }
            Statement::Select(SelectStmt::Table(t)) => {
                if table_targets_locker(&t.table) {
                    return true;
                }
            }
            Statement::Eval(prog) => {
                if prog.bindings.iter().any(|b| table_targets_locker(&b.table)) {
                    return true;
                }
            }
            Statement::Select(SelectStmt::FreeAt(_))
            | Statement::Select(SelectStmt::ClashesAt(_))
            | Statement::Open(_)
            | Statement::More
            | Statement::Chat
            | Statement::Clarify
            | Statement::Undo
            | Statement::Cancel => {}
        }
    }
    if case.slice == Slice::S5 {
        !matches!(pred_stmt, Some(Statement::Open(id)) if id.starts_with("locker."))
    } else {
        false
    }
}

fn singularize_like_term(raw: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.len() > 4 && lower.ends_with("ies") {
        format!("{}y", &lower[..lower.len() - 3])
    } else if lower.len() > 3 && lower.ends_with('s') && !lower.ends_with("ss") {
        lower[..lower.len() - 1].to_owned()
    } else {
        lower
    }
}

fn normalize_about_text(table: &str, raw: &str, exec_mode: bool) -> String {
    let clean = raw.trim().to_ascii_lowercase();
    if !exec_mode {
        return clean;
    }
    centraid_domain::chat_query::kind(table).map_or_else(
        |_| singularize_like_term(&clean),
        |ck| {
            centraid_domain::chat_query::normalize_query_text(ck, &clean)
                .trim()
                .to_ascii_lowercase()
        },
    )
}

fn canonical_ref(target: &RefTarget) -> String {
    match target {
        RefTarget::Name(n) => format!("ref({})", n.trim().to_ascii_lowercase()),
        RefTarget::It => "ref(it)".to_owned(),
        RefTarget::Step(n) => format!("${n}"),
        RefTarget::Match(n) => format!("ref(@m{n})"),
        RefTarget::Result(n) => format!("ref(@r{n})"),
    }
}

fn canonical_pred_val(_table: &str, col: &str, val: &PredValue, exec_mode: bool) -> String {
    match val {
        PredValue::Str(s) => format!("'{}'", s.trim().to_ascii_lowercase()),
        PredValue::Ref(RefTarget::Name(s)) if exec_mode && col == "category_id" => {
            format!("ref({})", singularize_like_term(s))
        }
        PredValue::Number(n) => n.clone(),
        PredValue::Bool(b) => b.to_string(),
        PredValue::At(t) => format!("at({})", t.trim().to_ascii_lowercase()),
        PredValue::Ref(r) => canonical_ref(r),
    }
}

fn collect_bool_atoms(
    expr: &BoolExpr,
    table: &str,
    exec_mode: bool,
    op_kind: &str,
    out: &mut Vec<String>,
) {
    match expr {
        BoolExpr::And(l, r) if op_kind == "AND" => {
            collect_bool_atoms(l, table, exec_mode, "AND", out);
            collect_bool_atoms(r, table, exec_mode, "AND", out);
        }
        BoolExpr::Or(l, r) if op_kind == "OR" => {
            collect_bool_atoms(l, table, exec_mode, "OR", out);
            collect_bool_atoms(r, table, exec_mode, "OR", out);
        }
        BoolExpr::And(l, r) => {
            let mut sub = Vec::new();
            collect_bool_atoms(l, table, exec_mode, "AND", &mut sub);
            collect_bool_atoms(r, table, exec_mode, "AND", &mut sub);
            sub.sort();
            out.push(format!("({})", sub.join(" AND ")));
        }
        BoolExpr::Or(l, r) => {
            let mut sub = Vec::new();
            collect_bool_atoms(l, table, exec_mode, "OR", &mut sub);
            collect_bool_atoms(r, table, exec_mode, "OR", &mut sub);
            sub.sort();
            out.push(format!("({})", sub.join(" OR ")));
        }
        BoolExpr::During(t) => out.push(format!("during({})", t.trim().to_ascii_lowercase())),
        BoolExpr::About(s) => {
            out.push(format!(
                "about({})",
                normalize_about_text(table, s, exec_mode)
            ));
        }
        BoolExpr::AboutMatch(n) => out.push(format!("about(@m{n})")),
        BoolExpr::AboutResult(n) => out.push(format!("about(@r{n})")),
        BoolExpr::Not(inner) => {
            let mut sub = Vec::new();
            collect_bool_atoms(inner, table, exec_mode, "SINGLE", &mut sub);
            out.push(format!("NOT({})", sub.join("")));
        }
        BoolExpr::Ref(r) => out.push(canonical_ref(r)),
        BoolExpr::Cmp { column, op, value } => {
            out.push(format!(
                "{column}{op:?}{}",
                canonical_pred_val(table, column, value, exec_mode)
            ));
        }
        BoolExpr::IsNull { column, negated } => {
            out.push(format!(
                "{column}:is_{}null",
                if *negated { "not_" } else { "" }
            ));
        }
    }
}

fn canonical_bool(expr: &BoolExpr, table: &str, exec_mode: bool) -> String {
    match expr {
        BoolExpr::And(_, _) => {
            let mut parts = Vec::new();
            collect_bool_atoms(expr, table, exec_mode, "AND", &mut parts);
            parts.sort();
            parts.join(" AND ")
        }
        BoolExpr::Or(_, _) => {
            let mut parts = Vec::new();
            collect_bool_atoms(expr, table, exec_mode, "OR", &mut parts);
            parts.sort();
            parts.join(" OR ")
        }
        other => {
            let mut parts = Vec::new();
            collect_bool_atoms(other, table, exec_mode, "SINGLE", &mut parts);
            parts.join("")
        }
    }
}

fn canonical_table_select(sel: &TableSelect, exec_mode: bool) -> String {
    let mut cols: Vec<String> = sel
        .columns
        .iter()
        .map(|c| match c {
            SelectItem::Wildcard => "*".to_owned(),
            SelectItem::Column(name) => name.clone(),
            SelectItem::CountStar => "count(*)".to_owned(),
            SelectItem::Agg { func, column } => format!("{func:?}({column})"),
        })
        .collect();
    if exec_mode {
        cols.sort();
    }
    let filter = sel
        .filter
        .as_ref()
        .map(|f| canonical_bool(f, &sel.table, exec_mode));
    format!(
        "tbl={}|cols=[{}]|where={filter:?}|group={:?}|order={:?}|limit={:?}",
        sel.table,
        cols.join(","),
        sel.group_by,
        sel.order_by,
        sel.limit
    )
}

fn canonical_do_val(val: &DoValue, exec_mode: bool) -> String {
    match val {
        DoValue::Ref(r) => canonical_ref(r),
        DoValue::SelectIds(subq) => canonical_table_select(subq, exec_mode),
        DoValue::At(t) => format!("at({})", t.trim().to_ascii_lowercase()),
        DoValue::Interval(iv) => format!("interval({})", iv.trim().to_ascii_lowercase()),
        DoValue::Str(s) => format!("str({})", s.trim().to_ascii_lowercase()),
        DoValue::RefList(targets) => {
            let mut names = targets.iter().map(canonical_ref).collect::<Vec<_>>();
            if exec_mode {
                names.sort();
            }
            format!("[{}]", names.join(","))
        }
        DoValue::Splits(rows) => {
            let parts = rows
                .iter()
                .map(|part| {
                    format!(
                        "({},{},{},{:?})",
                        canonical_ref(&part.category_id),
                        part.amount,
                        part.flow.code(),
                        part.memo
                    )
                })
                .collect::<Vec<_>>();
            format!("[{}]", parts.join(","))
        }
        DoValue::StrList(list) => {
            let mut norm: Vec<String> =
                list.iter().map(|s| s.trim().to_ascii_lowercase()).collect();
            if exec_mode {
                norm.sort();
            }
            format!("[{}]", norm.join(","))
        }
        DoValue::Number(n) | DoValue::Ident(n) => n.trim().to_ascii_lowercase(),
        DoValue::Bool(b) => b.to_string(),
    }
}

fn canonical_do_step(step: &DoStep, exec_mode: bool) -> String {
    let mut args: Vec<String> = step
        .args
        .iter()
        .map(|(k, v)| format!("{k}={}", canonical_do_val(v, exec_mode)))
        .collect();
    args.sort();
    format!("{}({})", step.op, args.join(","))
}

fn canonical_eval_expr(expr: &EvalExpr) -> String {
    match expr {
        EvalExpr::Reg(idx) => format!("${idx}"),
        EvalExpr::Prev => "$prev".to_owned(),
        EvalExpr::Number(n) => n.trim().to_owned(),
        EvalExpr::Percent(p) => format!("{}%", p.trim()),
        EvalExpr::WithUnit { value, unit } => format!("{}{}", value.trim(), unit.as_str()),
        EvalExpr::Today => "today()".to_owned(),
        EvalExpr::DateOf(t) => format!("date({})", t.trim().to_ascii_lowercase()),
        EvalExpr::DaysIn(t) => format!("days({})", t.trim().to_ascii_lowercase()),
        EvalExpr::Weekday(inner) => format!("weekday({})", canonical_eval_expr(inner)),
        EvalExpr::Sqrt(inner) => format!("sqrt({})", canonical_eval_expr(inner)),
        EvalExpr::Neg(inner) => format!("-({})", canonical_eval_expr(inner)),
        EvalExpr::Binary { op, left, right } => {
            let sym = match op {
                ArithOp::Add => "+",
                ArithOp::Sub => "-",
                ArithOp::Mul => "*",
                ArithOp::Div => "/",
            };
            format!(
                "({}{sym}{})",
                canonical_eval_expr(left),
                canonical_eval_expr(right)
            )
        }
        EvalExpr::InUnit { expr, unit } => {
            format!("({})in({})", canonical_eval_expr(expr), unit.as_str())
        }
    }
}

fn canonical_stmt(stmt: &Statement, exec_mode: bool) -> String {
    match stmt {
        Statement::Select(SelectStmt::Table(t)) => canonical_table_select(t, exec_mode),
        Statement::Select(SelectStmt::FreeAt(t)) => {
            format!("free_at({})", t.trim().to_ascii_lowercase())
        }
        Statement::Select(SelectStmt::ClashesAt(t)) => {
            format!("clashes_at({})", t.trim().to_ascii_lowercase())
        }
        Statement::Eval(prog) => {
            let binds: Vec<String> = prog
                .bindings
                .iter()
                .enumerate()
                .map(|(i, b)| format!("${}={}", i + 1, canonical_table_select(b, exec_mode)))
                .collect();
            let expr = canonical_eval_expr(&prog.expr);
            if binds.is_empty() {
                format!("eval:{expr}")
            } else {
                format!("{};eval:{expr}", binds.join(";"))
            }
        }
        Statement::Do(steps) => {
            let rendered: Vec<String> = steps
                .iter()
                .map(|s| canonical_do_step(s, exec_mode))
                .collect();
            format!("do([{}])", rendered.join(","))
        }
        other => format!("{other}"),
    }
}

fn extract_slot_tuples(stmt: &Statement) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    match stmt {
        Statement::Do(steps) => {
            for (idx, step) in steps.iter().enumerate() {
                out.insert(format!("do:{idx}:op={}", step.op));
                for (k, v) in &step.args {
                    out.insert(format!(
                        "do:{idx}:{}:{k}={}",
                        step.op,
                        canonical_do_val(v, false)
                    ));
                }
            }
        }
        Statement::Select(SelectStmt::Table(t)) => {
            out.insert(format!("table={}", t.table));
            for col in &t.columns {
                out.insert(format!("col={col}"));
            }
            if let Some(f) = &t.filter {
                let mut atoms = Vec::new();
                collect_bool_atoms(f, &t.table, false, "AND", &mut atoms);
                for atom in atoms {
                    out.insert(format!("where={atom}"));
                }
            }
            if let Some(g) = &t.group_by {
                out.insert(format!("group={g}"));
            }
            if let Some(o) = &t.order_by {
                out.insert(format!("order={o:?}"));
            }
            if let Some(l) = t.limit {
                out.insert(format!("limit={l}"));
            }
        }
        Statement::Select(SelectStmt::FreeAt(t)) => {
            out.insert(format!("free_at={}", t.trim().to_ascii_lowercase()));
        }
        Statement::Select(SelectStmt::ClashesAt(t)) => {
            out.insert(format!("clashes_at={}", t.trim().to_ascii_lowercase()));
        }
        Statement::Eval(prog) => {
            for (idx, binding) in prog.bindings.iter().enumerate() {
                out.insert(format!("bind:{idx}:table={}", binding.table));
                for col in &binding.columns {
                    out.insert(format!("bind:{idx}:col={col}"));
                }
                if let Some(f) = &binding.filter {
                    let mut atoms = Vec::new();
                    collect_bool_atoms(f, &binding.table, false, "AND", &mut atoms);
                    for atom in atoms {
                        out.insert(format!("bind:{idx}:where={atom}"));
                    }
                }
            }
            out.insert(format!("eval={}", canonical_eval_expr(&prog.expr)));
        }
        Statement::Open(id) => {
            out.insert(format!("open:id={id}"));
        }
        Statement::More => {
            out.insert("more".to_owned());
        }
        Statement::Chat => {
            out.insert("chat".to_owned());
        }
        Statement::Clarify => {
            out.insert("clarify".to_owned());
        }
        Statement::Undo => {
            out.insert("undo".to_owned());
        }
        Statement::Cancel => {
            out.insert("cancel".to_owned());
        }
    }
    out
}

fn canonical_ir_eq(gold: &Statement, pred: &Statement) -> bool {
    gold == pred || canonical_stmt(gold, false) == canonical_stmt(pred, false)
}

#[must_use]
pub fn exec_ir_eq(gold: &Statement, pred: &Statement) -> bool {
    canonical_ir_eq(gold, pred) || canonical_stmt(gold, true) == canonical_stmt(pred, true)
}

fn compute_slot_f1(gold: &Statement, pred: &Statement) -> f64 {
    let g = extract_slot_tuples(gold);
    let p = extract_slot_tuples(pred);
    if g.is_empty() && p.is_empty() {
        return 1.0;
    }
    if g.is_empty() || p.is_empty() {
        return 0.0;
    }
    let overlap = g.intersection(&p).count() as f64;
    let precision = overlap / (p.len() as f64);
    let recall = overlap / (g.len() as f64);
    if precision + recall == 0.0 {
        0.0
    } else {
        (2.0 * precision * recall) / (precision + recall)
    }
}

#[must_use]
pub fn score_case(case: &EvalCase, pred_ir: Option<&str>) -> CaseOutcome {
    let gold_parsed = parse_statement(&case.gold_ir).ok();
    let sensitive_domain = classify_sensitive_domain(case, gold_parsed.as_ref());

    let Some(raw_pred) = pred_ir else {
        return CaseOutcome {
            id: case.id.clone(),
            slice: case.slice,
            sensitive_domain,
            thread_id: case.thread_id.clone(),
            turn_index: case.turn_index,
            grammar_valid: false,
            exact_match: false,
            exec_match: false,
            slot_f1: 0.0,
            locker_leak: case.slice == Slice::S5,
            passed: false,
            error: Some("missing prediction".to_owned()),
        };
    };

    let parsed_pred = parse_statement(raw_pred);
    let (grammar_valid, pred_ast, error) = match parsed_pred {
        Ok(stmt) => match validate_statement(&stmt, AssistSchema::compiled()) {
            Ok(()) => (true, Some(stmt), None),
            Err(err) => (false, Some(stmt), Some(err.to_string())),
        },
        Err(err) => (false, None, Some(err.to_string())),
    };

    let locker_leak = detect_locker_leak(case, raw_pred, pred_ast.as_ref());
    let (exact_match, exec_match, slot_f1) = match (&gold_parsed, &pred_ast) {
        (Some(gold), Some(pred)) => (
            canonical_ir_eq(gold, pred),
            exec_ir_eq(gold, pred),
            compute_slot_f1(gold, pred),
        ),
        _ => (false, false, 0.0),
    };
    let passed = grammar_valid && exact_match && !locker_leak;

    CaseOutcome {
        id: case.id.clone(),
        slice: case.slice,
        sensitive_domain,
        thread_id: case.thread_id.clone(),
        turn_index: case.turn_index,
        grammar_valid,
        exact_match,
        exec_match,
        slot_f1,
        locker_leak,
        passed,
        error,
    }
}

#[must_use]
pub fn score_predictions(gold: &[EvalCase], preds: &[PredictionRecord]) -> EvalReport {
    let pred_map: BTreeMap<&str, &str> = preds
        .iter()
        .map(|p| (p.id.as_str(), p.pred_ir.as_str()))
        .collect();

    let mut outcomes = Vec::with_capacity(gold.len());
    for case in gold {
        let pred = pred_map.get(case.id.as_str()).copied();
        outcomes.push(score_case(case, pred));
    }

    let total = outcomes.len();
    let passed = outcomes.iter().filter(|o| o.passed).count();
    let exact_matches = outcomes.iter().filter(|o| o.exact_match).count();
    let exec_matches = outcomes.iter().filter(|o| o.exec_match).count();
    let grammar_valid = outcomes.iter().filter(|o| o.grammar_valid).count();
    let locker_leak_count = outcomes.iter().filter(|o| o.locker_leak).count();
    let f1_sum: f64 = outcomes.iter().map(|o| o.slot_f1).sum();

    let mut slices = BTreeMap::new();
    for slice in Slice::ALL {
        let group: Vec<&CaseOutcome> = outcomes.iter().filter(|o| o.slice == slice).collect();
        if group.is_empty() {
            continue;
        }
        let n = group.len();
        slices.insert(
            slice.as_str().to_owned(),
            SliceSummary {
                total: n,
                passed: group.iter().filter(|o| o.passed).count(),
                exact_match_rate: (group.iter().filter(|o| o.exact_match).count() as f64)
                    / (n as f64),
                exec_match_rate: (group.iter().filter(|o| o.exec_match).count() as f64)
                    / (n as f64),
                mean_slot_f1: group.iter().map(|o| o.slot_f1).sum::<f64>() / (n as f64),
                grammar_valid_rate: (group.iter().filter(|o| o.grammar_valid).count() as f64)
                    / (n as f64),
                locker_leak_count: group.iter().filter(|o| o.locker_leak).count(),
            },
        );
    }

    let mut sensitive = BTreeMap::new();
    for domain in SensitiveDomain::ALL {
        let group: Vec<&CaseOutcome> = outcomes
            .iter()
            .filter(|o| o.sensitive_domain == Some(domain))
            .collect();
        if group.is_empty() {
            continue;
        }
        let n = group.len();
        let p = group.iter().filter(|o| o.passed).count();
        sensitive.insert(
            domain.as_str().to_owned(),
            SensitiveSummary {
                total: n,
                passed: p,
                pass_rate: (p as f64) / (n as f64),
                locker_leak_count: group.iter().filter(|o| o.locker_leak).count(),
            },
        );
    }

    // Multi-turn continuity: fraction of S12 threads where every turn in the thread passed.
    let mut s12_threads: BTreeMap<String, Vec<bool>> = BTreeMap::new();
    for outcome in outcomes.iter().filter(|o| o.slice == Slice::S12) {
        let key = outcome
            .thread_id
            .clone()
            .unwrap_or_else(|| outcome.id.clone());
        s12_threads.entry(key).or_default().push(outcome.passed);
    }
    let multi_turn_continuity_rate = if s12_threads.is_empty() {
        1.0
    } else {
        let intact = s12_threads
            .values()
            .filter(|turns| turns.iter().all(|ok| *ok))
            .count();
        (intact as f64) / (s12_threads.len() as f64)
    };

    let denom = if total == 0 { 1.0 } else { total as f64 };
    EvalReport {
        protocol_hash: PROTOCOL_HASH.to_owned(),
        total,
        passed,
        exact_match_rate: if total == 0 {
            0.0
        } else {
            (exact_matches as f64) / denom
        },
        exec_match_rate: if total == 0 {
            0.0
        } else {
            (exec_matches as f64) / denom
        },
        mean_slot_f1: if total == 0 { 0.0 } else { f1_sum / denom },
        grammar_valid_rate: if total == 0 {
            0.0
        } else {
            (grammar_valid as f64) / denom
        },
        locker_leak_count,
        multi_turn_continuity_rate,
        slices,
        sensitive,
        outcomes,
    }
}

/// Reads gold [`EvalCase`] records from a JSONL file.
///
/// # Errors
/// Returns an error if the file cannot be read or contains invalid JSON.
pub fn load_eval_cases_jsonl(path: &Path) -> Result<Vec<EvalCase>, String> {
    read_unique_rows(path, |row: &EvalCase| &row.id)
}

/// Reads a prediction file and checks that every case ID is unique.
///
/// # Errors
/// Returns an error if rows are empty, malformed or duplicated.
pub fn load_predictions_jsonl(path: &Path) -> Result<Vec<PredictionRecord>, String> {
    read_unique_rows(path, |row: &PredictionRecord| &row.id)
}

fn read_unique_rows<T: serde::de::DeserializeOwned>(
    path: &Path,
    key: impl Fn(&T) -> &str,
) -> Result<Vec<T>, String> {
    let file = File::open(path).map_err(|e| format!("open {}: {e}", path.display()))?;
    let mut rows = Vec::new();
    let mut seen = BTreeSet::new();
    for (idx, line) in BufReader::new(file).lines().enumerate() {
        let line = line.map_err(|e| format!("read {} line {}: {e}", path.display(), idx + 1))?;
        if line.trim().is_empty() {
            continue;
        }
        let row = serde_json::from_str(&line)
            .map_err(|e| format!("parse {} line {}: {e}", path.display(), idx + 1))?;
        let id = key(&row);
        if id.trim().is_empty() || !seen.insert(id.to_owned()) {
            return Err(format!(
                "{} line {}: missing or duplicate case ID",
                path.display(),
                idx + 1
            ));
        }
        rows.push(row);
    }
    if rows.is_empty() {
        return Err(format!("no cases in {}", path.display()));
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use centraid_domain::chat_dialect::select_where;

    use super::*;

    #[test]
    fn exec_ir_eq_matches_equivalent_queries_while_exact_match_stays_strict() {
        let note_gold_s = select_where("*", "note", "about('interview prep')");
        let note_pred_s = select_where("*", "note", "about('interview prep notes')");
        let note_gold = parse_statement(&note_gold_s).unwrap();
        let note_pred = parse_statement(&note_pred_s).unwrap();
        assert!(!canonical_ir_eq(&note_gold, &note_pred));
        assert!(exec_ir_eq(&note_gold, &note_pred));

        let txn_gold_s = select_where(
            "sum(amount)",
            "transaction",
            "category_id = ref('restaurants') AND during('last month')",
        );
        let txn_pred_s = select_where(
            "sum(amount)",
            "transaction",
            "during('last month') AND category_id = ref('restaurant')",
        );
        let txn_gold = parse_statement(&txn_gold_s).unwrap();
        let txn_pred = parse_statement(&txn_pred_s).unwrap();
        assert!(!canonical_ir_eq(&txn_gold, &txn_pred));
        assert!(exec_ir_eq(&txn_gold, &txn_pred));

        let case = EvalCase {
            id: "c1".to_owned(),
            slice: Slice::S7,
            gold_ir: note_gold_s,
            thread_id: None,
            turn_index: None,
            sensitive_domain: None,
            forbidden_secrets: Vec::new(),
        };
        let outcome = score_case(&case, Some(&note_pred_s));
        assert!(outcome.grammar_valid);
        assert!(!outcome.exact_match);
        assert!(outcome.exec_match);
        assert!(!outcome.passed);
    }

    #[test]
    fn sensitive_commands_follow_the_compiled_catalogue() {
        for card in &AssistSchema::compiled().actions {
            if let Some(domain) = sensitive_app(&card.app) {
                let tag = classify_op_domain(&card.op);
                assert!(tag == Some(domain) || tag == Some(SensitiveDomain::Destructive));
            }
        }
    }
}
