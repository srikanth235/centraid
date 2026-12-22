//! Every statement the assistant's query compiler can build, over every chat kind, explained.
#![allow(dead_code)]

use centraid_domain::chat::{ChatKind, KINDS};
use centraid_domain::chat_query::{
    Aggregate, AggregateShape, Bind, Boundary, Compiled, Filter, Matched, Predicate, Sort, Stamp,
    Window, matched,
};
use centraid_domain::read::plan::{Line, explain};
use rusqlite::Connection;

pub struct Shape {
    pub kind: &'static str,
    pub label: String,
    pub shape: String,
    pub sql: String,
    pub plan: Vec<Line>,
}

fn filter(kind: &ChatKind, name: &str, value: &str) -> Predicate {
    Predicate {
        kind: kind.id.into(),
        fields: vec![Filter {
            name: name.into(),
            value: value.into(),
            zone: "UTC".into(),
        }],
        ..Predicate::default()
    }
}

fn value_for(ty: &str, enums: &[(&'static str, &'static str)]) -> Option<String> {
    Some(match ty {
        "text" => "x".into(),
        "number" => "1".into(),
        "bool" => "true".into(),
        "money" => "1.00 USD".into(),
        "date" => "2026-11-04".into(),
        "enum" => enums.first()?.0.to_owned(),
        _ => return None,
    })
}

fn predicates(kind: &ChatKind) -> Vec<(String, Predicate)> {
    let mut out = vec![(
        "plain".to_owned(),
        Predicate {
            kind: kind.id.into(),
            ..Predicate::default()
        },
    )];
    out.push(("title".into(), filter(kind, "title", "x")));
    for field in kind.fields {
        if let Some(value) = value_for(field.kind, field.values) {
            out.push((
                format!("field {}", field.name),
                filter(kind, field.name, &value),
            ));
        }
    }
    if let Some((name, _)) = kind.date {
        out.push((
            format!("date {name}"),
            filter(
                kind,
                &name.replace(' ', "_"),
                if kind.id == "budget" {
                    "2026-11"
                } else {
                    "2026-11-04"
                },
            ),
        ));
    }
    if kind.id == "transaction" {
        out.push(("related category".into(), filter(kind, "related", "fuel")));
        out.push(("related titles".into(), filter(kind, "related", "pharmacy")));
    }
    if kind.id == "daily_figure" {
        let mut weighed = filter(kind, "metric", "weight_kg");
        out.push(("reading".into(), weighed.clone()));
        weighed
            .fields
            .extend(filter(kind, "day", "2026-11-04").fields);
        out.push(("reading on a day".into(), weighed));
    }
    if kind.id == "task" {
        let mut due = filter(kind, "status", "open");
        due.fields
            .extend(filter(kind, "due_before", "2026-11-05").fields);
        out.push(("open and due by".into(), due));
    }
    out.push((
        "only".into(),
        Predicate {
            only: Some(vec![vec![1; 16]]),
            ..filter(kind, "title", "x")
        },
    ));
    out.push((
        "only several".into(),
        Predicate {
            only: Some(vec![vec![1; 16], vec![2; 16]]),
            ..filter(kind, "title", "x")
        },
    ));
    out.push((
        "omitted".into(),
        Predicate {
            omitted: vec![vec![2; 16]],
            ..filter(kind, "title", "x")
        },
    ));
    out.push((
        "except".into(),
        Predicate {
            except: vec![filter(kind, "title", "y")],
            ..filter(kind, "title", "x")
        },
    ));
    out
}

fn statements(kind: &ChatKind, m: &Matched) -> Vec<(String, Compiled)> {
    let window = Window {
        month: "2026-11".into(),
        next_month: "2026-12".into(),
        since_ms: 1,
    };
    let at = match kind.id {
        "daily_figure" => Boundary {
            stamp: Stamp::Text("2026-11-04".into()),
            key: b"2026-11-04:steps".to_vec(),
        },
        "budget" => Boundary {
            stamp: Stamp::Text("2026-11".into()),
            key: format!("{}/2026-11", "03".repeat(16)).into_bytes(),
        },
        _ => Boundary {
            stamp: Stamp::Int(1),
            key: vec![3; 16],
        },
    };
    let mut out = vec![("count".to_owned(), m.count(1001))];
    if let Some(ids) = m.ids(1000) {
        out.push(("ids".into(), ids));
    }
    out.push((
        "first page".into(),
        m.page(None, Sort::NewestFirst, 12).expect("a page"),
    ));
    out.push((
        "next page".into(),
        m.page(Some(&at), Sort::NewestFirst, 12).expect("a page"),
    ));
    out.push((
        "previous page".into(),
        m.page(Some(&at), Sort::OldestFirst, 12).expect("a page"),
    ));
    for field in kind
        .fields
        .iter()
        .filter(|f| matches!(f.kind, "number" | "money"))
    {
        for op in [
            Aggregate::Sum(field.name.into()),
            Aggregate::Avg(field.name.into()),
        ] {
            if let Ok(query) = m.aggregate(&op, &window) {
                let mut compiled = query.compiled;
                if let AggregateShape::PerAccount { accounts, .. } = query.shape {
                    out.push((format!("{op:?} accounts"), accounts));
                    compiled.binds.push(Bind::Blob(vec![4; 16]));
                }
                out.push((format!("{op:?}"), compiled));
            }
        }
    }
    out
}

fn bound(
    compiled: &Compiled,
) -> impl FnOnce(&mut rusqlite::Statement<'_>) -> rusqlite::Result<()> + '_ {
    move |statement| {
        for (index, value) in compiled.binds.iter().enumerate() {
            let slot = index + 1;
            match value {
                Bind::Text(t) => statement.raw_bind_parameter(slot, t)?,
                Bind::Int(i) => statement.raw_bind_parameter(slot, i)?,
                Bind::Real(r) => statement.raw_bind_parameter(slot, r)?,
                Bind::Blob(b) => statement.raw_bind_parameter(slot, b)?,
            }
        }
        Ok(())
    }
}

pub fn explained(connection: &Connection) -> Vec<Shape> {
    let mut out = Vec::new();
    for kind in KINDS.iter().filter(|k| k.app != "locker") {
        for (label, predicate) in predicates(kind) {
            let Ok(m) = matched(&predicate) else { continue };
            for (shape, compiled) in statements(kind, &m) {
                let plan =
                    explain(connection, &compiled.sql, bound(&compiled)).unwrap_or_else(|e| {
                        panic!("{} {label} {shape}: {e}\n{}", kind.id, compiled.sql)
                    });
                out.push(Shape {
                    kind: kind.id,
                    label: label.clone(),
                    shape,
                    sql: compiled.sql,
                    plan,
                });
            }
        }
    }
    out
}
