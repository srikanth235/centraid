//! EVERY STATEMENT THE ASSISTANT'S QUERY COMPILER CAN BUILD, held to the query plan: each chat
//! kind × each shape (count, ids, page forward and back, sum, mean) × each filter the kind's fields
//! allow, plus `only`, `omitted` and `except`, explained over the founded schema. A statement may
//! SEARCH; none may scan a table or build a temporary b-tree for its order.

mod common;

use std::collections::BTreeSet;

use centraid_domain::chat::{ChatKind, KINDS};
use centraid_domain::chat_query::{
    Aggregate, AggregateShape, Bind, Boundary, Compiled, Filter, Matched, Predicate, Sort, Stamp,
    matched,
};
use centraid_domain::read::plan::explain;
use common::World;
use rusqlite::{Connection, OpenFlags};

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
            filter(kind, &name.replace(' ', "_"), "2026-11-04"),
        ));
    }
    out.push((
        "only".into(),
        Predicate {
            only: Some(vec![1; 16]),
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
            if let Ok(query) = m.aggregate(&op) {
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

#[test]
fn every_statement_the_compiler_can_build_searches_and_never_sorts_in_a_temp_tree() {
    let world = World::new("chat-query-plans");
    let connection =
        Connection::open_with_flags(world.vault.path(), OpenFlags::SQLITE_OPEN_READ_ONLY)
            .expect("a file");
    let mut found = BTreeSet::new();
    let mut checked = 0;
    for kind in KINDS.iter().filter(|k| k.app != "locker") {
        for (label, predicate) in predicates(kind) {
            let m = match matched(&predicate) {
                Ok(m) => m,
                Err(_) => continue,
            };
            for (shape, compiled) in statements(kind, &m) {
                let plan =
                    explain(&connection, &compiled.sql, bound(&compiled)).unwrap_or_else(|e| {
                        panic!("{} {label} {shape}: {e}\n{}", kind.id, compiled.sql)
                    });
                checked += 1;
                for line in &plan {
                    let d = &line.detail;
                    let target = d.split_whitespace().nth(1).unwrap_or_default();
                    let scan =
                        d.starts_with("SCAN ") && target != "CONSTANT" && !target.starts_with('(');
                    if d.contains("TEMP B-TREE") || scan {
                        found.insert(format!("{} | {shape} | {d}", kind.id));
                    }
                }
            }
        }
    }
    assert!(checked > 100, "{checked} statements");
    assert!(
        found.is_empty(),
        "{} findings:\n{}",
        found.len(),
        found.iter().cloned().collect::<Vec<_>>().join("\n")
    );
}
