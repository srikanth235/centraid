use std::collections::{BTreeMap, BTreeSet};

use centraid_assist::ast::{BoolExpr, DoValue, SelectItem, SelectStmt, Statement, TableSelect};
use centraid_assist::schema::AssistSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrainingCoverage {
    pub actions: BTreeMap<String, Uses>,
    pub reads: BTreeMap<String, Uses>,
    pub guides: BTreeMap<String, usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Uses {
    pub count: usize,
    pub fields: BTreeMap<String, usize>,
}

impl Uses {
    fn new(fields: impl Iterator<Item = String>) -> Self {
        Self {
            count: 0,
            fields: fields.map(|field| (field, 0)).collect(),
        }
    }

    fn record<'a>(&mut self, fields: impl IntoIterator<Item = &'a str>) {
        self.count += 1;
        for name in fields {
            if let Some(count) = self.fields.get_mut(name) {
                *count += 1;
            }
        }
    }
}

impl TrainingCoverage {
    pub(crate) fn new(schema: &AssistSchema) -> Self {
        Self {
            actions: schema
                .actions
                .iter()
                .map(|a| {
                    (
                        a.op.clone(),
                        Uses::new(a.fields.iter().map(|f| f.name.clone())),
                    )
                })
                .collect(),
            reads: schema
                .tables
                .iter()
                .map(|t| {
                    (
                        t.name.clone(),
                        Uses::new(t.columns.iter().map(|c| c.name.clone())),
                    )
                })
                .collect(),
            guides: schema.guides.iter().map(|g| (g.id.clone(), 0)).collect(),
        }
    }

    pub(crate) fn record(&mut self, stmt: &Statement) {
        match stmt {
            Statement::Do(steps) => {
                for step in steps {
                    if let Some(action) = self.actions.get_mut(&step.op) {
                        action.record(step.args.iter().map(|(name, _)| name.as_str()));
                    }
                    for (_, value) in &step.args {
                        if let DoValue::SelectIds(query) = value {
                            self.query(query);
                        }
                    }
                }
            }
            Statement::Select(SelectStmt::Table(query)) => self.query(query),
            Statement::Eval(program) => {
                for query in &program.bindings {
                    self.query(query);
                }
            }
            Statement::Open(id) => {
                if let Some(uses) = self.guides.get_mut(id) {
                    *uses += 1;
                }
            }
            _ => {}
        }
    }

    fn query(&mut self, query: &TableSelect) {
        let Some(view) = self.reads.get_mut(&query.table) else {
            return;
        };
        let mut fields = BTreeSet::new();
        for projection in &query.columns {
            if let SelectItem::Column(name) | SelectItem::Agg { column: name, .. } = projection {
                fields.insert(name.as_str());
            }
        }
        fields.extend(query.group_by.as_deref());
        if let Some(order) = &query.order_by {
            fields.insert(&order.column);
        }
        if let Some(predicate) = &query.filter {
            predicate_fields(predicate, &mut fields);
        }
        view.record(fields);
    }

    pub(crate) fn gaps(&self) -> impl Iterator<Item = &String> {
        self.actions
            .iter()
            .chain(&self.reads)
            .filter_map(|(key, uses)| (uses.count == 0).then_some(key))
    }

    pub(crate) fn field_gaps(&self) -> Vec<String> {
        let mut out = Vec::new();
        for (prefix, map) in [("action", &self.actions), ("read", &self.reads)] {
            for (name, uses) in map {
                for (field, &count) in &uses.fields {
                    if count == 0 && !(prefix == "read" && field == "id") {
                        out.push(format!("{prefix}:{name}.{field}"));
                    }
                }
            }
        }
        out
    }
}

fn predicate_fields<'a>(expr: &'a BoolExpr, fields: &mut BTreeSet<&'a str>) {
    match expr {
        BoolExpr::Cmp { column, .. } | BoolExpr::IsNull { column, .. } => {
            fields.insert(column);
        }
        BoolExpr::Not(expr) => predicate_fields(expr, fields),
        BoolExpr::And(lhs, rhs) | BoolExpr::Or(lhs, rhs) => {
            predicate_fields(lhs, fields);
            predicate_fields(rhs, fields);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use centraid_assist::parse::parse_statement;
    use centraid_domain::chat_dialect::{eval_with, select_cols, select_where, subquery_ids};

    use super::*;

    #[test]
    fn counts_explicit_fields_once_per_query_including_nested_operations() {
        let mut coverage = TrainingCoverage::new(AssistSchema::compiled());
        let sum = select_where("sum(amount)", "txn", "flow = 'out' AND transfer = false");
        for query in [
            select_cols("*", "txn"),
            eval_with(&[&sum], "$1 + 1"),
            select_where("amount", "txn", "amount > 1 ORDER BY amount"),
            format!(
                "do(entity.trash(id={}))",
                subquery_ids("note", Some("title = 'Draft'"))
            ),
            "do(note.add(title='Receipt'), note.edit(id=$1, title='Receipts'))".into(),
        ] {
            coverage.record(&parse_statement(&query).expect("valid coverage fixture"));
        }
        assert_eq!(coverage.reads["txn"].count, 3);
        let fields = &coverage.reads["txn"].fields;
        assert_eq!(fields["title"], 0);
        assert_eq!(fields["amount"], 2);
        assert_eq!(fields["flow"], 1);
        assert_eq!(fields["transfer"], 1);
        assert_eq!(coverage.reads["note"].fields["title"], 1);
        assert_eq!(coverage.actions["entity.trash"].fields["id"], 1);
        assert_eq!(coverage.actions["note.add"].fields["title"], 1);
        assert_eq!(coverage.actions["note.edit"].fields["title"], 1);
        assert!(coverage.gaps().any(|name| name == "txn.add"));
    }
}
