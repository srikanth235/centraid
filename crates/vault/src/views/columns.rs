use std::collections::BTreeSet;

use super::View;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColType {
    Id,
    Text,
    Number,
    Money,
    Date,
    Bool,
    Enum(&'static [&'static str]),
    LinkRef(&'static [&'static str]),
}

impl ColType {
    #[must_use]
    pub fn is_comparable(self) -> bool {
        matches!(self, Self::Number | Self::Money | Self::Date)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColumnSource {
    Stored(super::Source),
    Computed(&'static str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrderKey {
    Chronological,
    Field(&'static str),
    Title,
    Birthday,
    Value,
    Computed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterOps {
    None,
    Equal,
    Equality,
    Range,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Group {
    pub op: &'static str,
    pub field: Option<&'static str>,
}

impl Group {
    #[must_use]
    pub fn order(self) -> &'static str {
        self.field.unwrap_or(self.op)
    }
}

const COUNT: Group = Group {
    op: "count",
    field: None,
};
const SUM_AMOUNT: Group = Group {
    op: "sum",
    field: Some("amount"),
};
const NUMERIC: &[&str] = &["sum", "avg", "min", "max"];

#[derive(Debug, Clone)]
pub struct ColumnDef {
    pub name: String,
    pub ty: ColType,
    pub unit: Option<&'static str>,
    pub source: ColumnSource,
    pub filter: FilterOps,
    pub null_test: bool,
    pub order: Option<OrderKey>,
    pub reductions: &'static [&'static str],
    pub groups: &'static [Group],
    pub scalar: bool,
    pub bind_reduction: bool,
}

impl ColumnDef {
    fn for_view(view: &View, name: String, ty: ColType, unit: Option<&'static str>) -> Self {
        let key = (view.id, name.as_str());
        let source = match key {
            (_, "id") => ColumnSource::Stored((view.table, view.pk)),
            ("note", "title") => ColumnSource::Stored(("note", "sort_title")),
            ("event", "day") => ColumnSource::Computed("occurrence day"),
            ("event", "duration_min") => ColumnSource::Computed("occurrence duration"),
            ("txn", "flow") => ColumnSource::Computed("payment direction"),
            ("txn", "month") => ColumnSource::Computed("posting month"),
            ("txn", "transfer") => ColumnSource::Computed("linked transfer"),
            ("person", "reconnect") => ColumnSource::Computed("reconnect status"),
            ("person", "birthday") => ColumnSource::Computed("birthday dates"),
            ("person", "phone" | "email") => ColumnSource::Computed("contact points"),
            ("event" | "task", "repeating") => ColumnSource::Computed("recurrence rule"),
            ("budget", "spent") => ColumnSource::Computed("posted spending"),
            ("budget", "remaining") => ColumnSource::Computed("budget headroom"),
            ("account", "balance") => ColumnSource::Computed("posted balance"),
            ("photo", "album_id") => ColumnSource::Computed("album membership"),
            ("photo", "with_person") => ColumnSource::Computed("depicted people"),
            ("event", "with_person") => ColumnSource::Computed("event guests"),
            ("workout", "with_person") => ColumnSource::Computed("workout participants"),
            (_, "about_person") => ColumnSource::Computed("linked people"),
            (_, "place_id") => ColumnSource::Stored((view.table, "place_id")),
            (_, "parent_id") => ColumnSource::Stored(("entity", "parent_id")),
            _ if name == view.name_source.1 => ColumnSource::Stored(view.name_source),
            _ => ColumnSource::Stored(
                view.date
                    .filter(|(k, _)| *k == name)
                    .map(|(_, source)| source)
                    .or_else(|| {
                        view.fields
                            .iter()
                            .find(|f| f.name == name)
                            .map(|f| f.source)
                    })
                    .expect("Every readable field must declare its source"),
            ),
        };
        let filter = match key {
            ("event", "day") | ("txn", "month") | (_, "id") => FilterOps::None,
            ("person", "birthday" | "reconnect") => FilterOps::Equal,
            _ if matches!(ty, ColType::LinkRef(_)) => FilterOps::Equal,
            _ if ty.is_comparable() => FilterOps::Range,
            _ => FilterOps::Equality,
        };
        let null_test = filter != FilterOps::None
            && matches!(ty, ColType::Date | ColType::LinkRef(_) | ColType::Text);
        let order = match key {
            (_, "title") => Some(OrderKey::Title),
            ("budget", "month")
            | ("rule", "created_at")
            | ("measurement", "day")
            | ("txn", "posted_on") => Some(OrderKey::Chronological),
            ("measurement", "value") => Some(OrderKey::Value),
            ("person", "birthday") => Some(OrderKey::Birthday),
            ("budget", "remaining" | "spent" | "amount") | ("account", "balance") => {
                Some(OrderKey::Computed)
            }
            ("person", "cadence_days")
            | ("task", "priority" | "done_at")
            | ("event", "starts")
            | ("task", "due")
            | ("photo", "taken_at")
            | ("note", "journal_on" | "created_at")
            | ("document", "expires_on" | "created_at")
            | (
                "workout",
                "starts" | "moving_s" | "distance_m" | "energy_kcal" | "heart_bpm" | "climb_m",
            )
            | ("account", "opening" | "opening_on")
            | ("txn", "amount") => {
                let field = view
                    .date
                    .map(|(k, _)| k)
                    .filter(|k| *k == name)
                    .or_else(|| view.fields.iter().find(|f| f.name == name).map(|f| f.name))
                    .expect("A field order must resolve to an existing view field");
                Some(OrderKey::Field(field))
            }
            _ => None,
        };
        let reductions: &'static [&str] = match key {
            ("txn", "amount")
            | ("account", "opening" | "balance")
            | ("budget", "amount" | "spent" | "remaining")
            | ("measurement", "value")
            | ("event", "duration_min")
            | ("workout", "moving_s" | "distance_m" | "energy_kcal" | "climb_m") => NUMERIC,
            ("workout", "heart_bpm") | ("person", "cadence_days") => &["avg", "min", "max"],
            _ => &[],
        };
        let groups: &'static [Group] = match key {
            ("txn", "account_id" | "category_id" | "title" | "month") => &[COUNT, SUM_AMOUNT],
            ("event", "day") | ("task", "status") => &[COUNT],
            _ => &[],
        };
        let scalar = matches!(
            key,
            ("document", "expires_on" | "created_at")
                | ("note", "created_at")
                | ("task", "due")
                | ("event", "starts")
                | ("workout", "starts" | "distance_m" | "moving_s")
                | ("txn", "amount")
                | ("measurement", "value")
                | ("budget", "amount" | "spent" | "remaining")
        );
        let bind_reduction = !reductions.is_empty() && key != ("account", "balance");
        Self {
            name,
            ty,
            unit,
            source,
            filter,
            null_test,
            order,
            reductions,
            groups,
            scalar,
            bind_reduction,
        }
    }

    fn search(name: &str, ty: ColType) -> Self {
        Self {
            name: name.to_owned(),
            ty,
            unit: None,
            source: ColumnSource::Computed("search result"),
            filter: if name == "kind" {
                FilterOps::Equal
            } else {
                FilterOps::None
            },
            null_test: false,
            order: None,
            reductions: &[],
            groups: &[],
            scalar: false,
            bind_reduction: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadScope {
    Records,
    TxnRules,
    Search(Vec<&'static str>),
}

#[derive(Debug, Clone)]
pub struct TableDef {
    pub name: String,
    pub app: &'static str,
    pub primary_date: Option<String>,
    pub searchable: bool,
    pub scope: ReadScope,
    pub columns: Vec<ColumnDef>,
}

impl TableDef {
    #[must_use]
    pub fn records(&self) -> bool {
        !matches!(self.scope, ReadScope::Search(_))
    }

    #[must_use]
    pub fn supports_ref(&self) -> bool {
        self.searchable && (!self.records() || self.column("id").is_some())
    }

    #[must_use]
    pub fn column(&self, name: &str) -> Option<&ColumnDef> {
        self.columns.iter().find(|c| c.name == name)
    }

    #[must_use]
    pub fn about_link(&self, target: &str) -> Option<&str> {
        self.columns
            .iter()
            .filter(|c| c.name != "parent_id" || target != self.name)
            .filter(|c| matches!(c.ty, ColType::LinkRef(targets) if targets.contains(&target)))
            .min_by_key(|c| c.name == "parent_id")
            .map(|c| c.name.as_str())
    }

    #[must_use]
    pub fn supports(
        &self,
        aggregate: Option<&str>,
        field: Option<&str>,
        group: Option<&str>,
        order: Option<&str>,
    ) -> bool {
        match (aggregate, field, group) {
            (None, None, None) => {
                order.is_none_or(|key| self.column(key).is_some_and(|c| c.order.is_some()))
            }
            (Some(op), field, Some(key)) => self.column(key).is_some_and(|c| {
                c.groups
                    .iter()
                    .any(|g| g.op == op && g.field == field && order.is_none_or(|o| g.order() == o))
            }),
            (Some("count"), None, None) => self.records() && order.is_none(),
            (Some(op), Some(field), None) => {
                order.is_none()
                    && self
                        .column(field)
                        .is_some_and(|c| c.reductions.contains(&op))
            }
            _ => false,
        }
    }
}

const VAULT_KIND_VALUES: &[&str] = &[
    "person", "event", "task", "note", "document", "photo", "album", "txn", "workout", "account",
    "category",
];

#[must_use]
pub fn table_from_kind(kind: &View) -> TableDef {
    let mut columns = Vec::new();
    let mut seen = BTreeSet::new();

    let mut push_col = |name: String, ty: ColType, unit: Option<&'static str>| {
        if seen.insert(name.clone()) {
            columns.push(ColumnDef::for_view(kind, name, ty, unit));
        }
    };

    if !matches!(kind.id, "measurement" | "budget") {
        push_col("id".to_owned(), ColType::Id, None);
    }

    match kind.name_source {
        ("entity", "title") => push_col("title".to_owned(), ColType::Text, None),
        ("budget", "category_id") => push_col(
            "category_id".to_owned(),
            ColType::LinkRef(&["category"]),
            None,
        ),
        ("rule", "match_text") => push_col("match_text".to_owned(), ColType::Text, None),
        _ => {}
    }

    let primary_date = kind.date.map(|(date_name, _)| {
        let col = date_name.to_owned();
        push_col(col.clone(), ColType::Date, None);
        col
    });

    if kind.id == "event" {
        push_col("day".to_owned(), ColType::Text, None);
    }
    if kind.id == "txn" {
        push_col(
            "flow".to_owned(),
            ColType::Enum(&crate::commands::money::FLOWS),
            None,
        );
        push_col("month".to_owned(), ColType::Text, None);
    }
    if kind.id == "person" {
        push_col("reconnect".to_owned(), ColType::Bool, None);
        push_col("birthday".to_owned(), ColType::Date, None);
        push_col("phone".to_owned(), ColType::Text, None);
        push_col("email".to_owned(), ColType::Text, None);
    }
    if matches!(kind.id, "event" | "task") {
        push_col("repeating".to_owned(), ColType::Bool, None);
    }
    if kind.id == "budget" {
        push_col("spent".to_owned(), ColType::Money, Some("major"));
        push_col("remaining".to_owned(), ColType::Money, Some("major"));
    }
    if kind.id == "account" {
        push_col("balance".to_owned(), ColType::Money, Some("major"));
    }

    for field in kind.fields {
        let ty = match field.kind {
            "text" if field.name == "category_id" => ColType::LinkRef(&["category"]),
            "text" if field.name == "account_id" => ColType::LinkRef(&["account"]),
            "text" if field.name == "parent_id" => {
                let child =
                    crate::model::Kind::parse(kind.id).expect("owner fields belong to entities");
                ColType::LinkRef(child.parent_kinds())
            }
            "number" => ColType::Number,
            "money" => ColType::Money,
            "bool" => ColType::Bool,
            "date" => ColType::Date,
            "enum" => ColType::Enum(field.values),
            _ => ColType::Text,
        };
        push_col(field.name.to_owned(), ty, field.unit);
    }

    for link in kind.links {
        if let Some(col_name) = link.column {
            push_col(
                col_name.to_owned(),
                ColType::LinkRef(std::slice::from_ref(&link.kind)),
                None,
            );
        }
    }
    if matches!(kind.id, "photo" | "event") {
        push_col("place_id".to_owned(), ColType::LinkRef(&["place"]), None);
    }

    let searchable = kind.id != "measurement";

    TableDef {
        name: kind.id.to_owned(),
        app: kind.app,
        primary_date,
        searchable,
        scope: if kind.id == "rule" {
            ReadScope::TxnRules
        } else {
            ReadScope::Records
        },
        columns,
    }
}

#[must_use]
pub fn vault_search_table() -> TableDef {
    TableDef {
        name: "vault".to_owned(),
        app: "vault",
        primary_date: Some("date".to_owned()),
        searchable: true,
        scope: ReadScope::Search(
            VAULT_KIND_VALUES
                .iter()
                .copied()
                .chain(["notebook", "folder", "task_list", "place", "rule"])
                .collect(),
        ),
        columns: vec![
            ColumnDef::search("kind", ColType::Enum(VAULT_KIND_VALUES)),
            ColumnDef::search("title", ColType::Text),
            ColumnDef::search("date", ColType::Date),
            ColumnDef::search("starred", ColType::Bool),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_about_link_targets_lists_not_subtasks() {
        let task = table_from_kind(crate::views::query::kind("task").unwrap());
        assert_eq!(task.about_link("task"), None);
        assert_eq!(task.about_link("task_list"), Some("parent_id"));
    }
}
