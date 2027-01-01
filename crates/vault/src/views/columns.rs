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
    pub fn is_aggregatable(self) -> bool {
        matches!(self, Self::Number | Self::Money)
    }

    #[must_use]
    pub fn is_comparable(self) -> bool {
        matches!(self, Self::Number | Self::Money | Self::Date)
    }

    #[must_use]
    pub fn is_groupable(self) -> bool {
        matches!(
            self,
            Self::Enum(_)
                | Self::Bool
                | Self::Date
                | Self::Text
                | Self::LinkRef(["account" | "category"])
        )
    }

    #[must_use]
    pub fn is_sortable(self) -> bool {
        matches!(self, Self::Date | Self::Number | Self::Money | Self::Text)
    }
}

#[derive(Debug, Clone)]
pub struct ColumnDef {
    pub name: String,
    pub ty: ColType,
    pub unit: Option<&'static str>,
}

#[derive(Debug, Clone)]
pub struct TableDef {
    pub name: String,
    pub app: &'static str,
    pub primary_date: Option<String>,
    pub searchable: bool,
    pub columns: Vec<ColumnDef>,
}

const VAULT_KIND_VALUES: &[&str] = &[
    "person",
    "event",
    "task",
    "note",
    "document",
    "photo",
    "album",
    "transaction",
    "workout",
    "account",
    "category",
];

#[must_use]
pub fn table_from_kind(kind: &View) -> TableDef {
    let mut columns = Vec::new();
    let mut seen = BTreeSet::new();

    let mut push_col = |name: String, ty: ColType, unit: Option<&'static str>| {
        if seen.insert(name.clone()) {
            columns.push(ColumnDef { name, ty, unit });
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
    if kind.id == "transaction" {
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
        columns: vec![
            ColumnDef {
                name: "kind".to_owned(),
                ty: ColType::Enum(VAULT_KIND_VALUES),
                unit: None,
            },
            ColumnDef {
                name: "title".to_owned(),
                ty: ColType::Text,
                unit: None,
            },
            ColumnDef {
                name: "date".to_owned(),
                ty: ColType::Date,
                unit: None,
            },
            ColumnDef {
                name: "starred".to_owned(),
                ty: ColType::Bool,
                unit: None,
            },
        ],
    }
}
