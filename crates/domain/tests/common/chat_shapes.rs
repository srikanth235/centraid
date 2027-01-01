//! Every statement the assistant's query compiler can build, over every chat kind, explained.
#![allow(dead_code)]

use centraid_domain::chat::{ChatKind, KINDS};
use centraid_domain::chat_query::{
    Aggregate, AggregateShape, Bind, Boundary, Compiled, EventRows, Filter, Matched, Predicate,
    Sort, Stamp, Window, child_rows, event_rows, matched, named_chat_items,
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

fn value_for(ty: &str, enums: &[&str]) -> Option<String> {
    Some(match ty {
        "text" => "x".into(),
        "number" => "1".into(),
        "bool" => "true".into(),
        "money" => "1.00 USD".into(),
        "date" => "2026-11-04".into(),
        "enum" => (*enums.first()?).to_owned(),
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
        let mut spent = filter(kind, "flow", "out");
        out.push(("spent".into(), spent.clone()));
        spent
            .fields
            .extend(filter(kind, "category_id", "category:food").fields);
        out.push(("spent in a category".into(), spent));
    }
    if kind.id == "budget" {
        out.push(("category".into(), filter(kind, "category_id", "Food")));
    }
    if kind.id == "photo" {
        out.push((
            "in_album id".into(),
            filter(kind, "album_id", "01890000-0000-7000-8000-000000000001"),
        ));
        out.push(("in_album title".into(), filter(kind, "album_id", "Goa")));
        out.push((
            "in_album null".into(),
            filter(kind, "album_id_null", "true"),
        ));
        out.push((
            "at_place id".into(),
            filter(kind, "place_id", "01890000-0000-7000-8000-000000000001"),
        ));
        out.push(("at_place title".into(), filter(kind, "place_id", "Goa")));
        out.push((
            "with_person id".into(),
            filter(kind, "with_person", "01890000-0000-7000-8000-000000000001"),
        ));
        out.push((
            "with_person title".into(),
            filter(kind, "with_person", "Ada"),
        ));
    }
    if kind.id == "note" {
        out.push((
            "in_notebook id".into(),
            filter(kind, "parent_id", "01890000-0000-7000-8000-000000000001"),
        ));
        out.push((
            "in_notebook title".into(),
            filter(kind, "parent_id", "Travel"),
        ));
        out.push((
            "about_person id".into(),
            filter(kind, "about_person", "01890000-0000-7000-8000-000000000001"),
        ));
        out.push((
            "about_person title".into(),
            filter(kind, "about_person", "Ada"),
        ));
    }
    if kind.id == "document" {
        out.push((
            "in_folder id".into(),
            filter(kind, "parent_id", "01890000-0000-7000-8000-000000000001"),
        ));
        out.push(("in_folder title".into(), filter(kind, "parent_id", "Tax")));
    }
    if kind.id == "event" {
        out.push((
            "with_person id".into(),
            filter(kind, "with_person", "01890000-0000-7000-8000-000000000001"),
        ));
        out.push((
            "with_person title".into(),
            filter(kind, "with_person", "Ada"),
        ));
        out.push((
            "at_place id".into(),
            filter(kind, "place_id", "01890000-0000-7000-8000-000000000001"),
        ));
        out.push(("at_place title".into(), filter(kind, "place_id", "Goa")));
    }
    if kind.id == "measurement" {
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
        out.push(("due null".into(), filter(kind, "due_null", "true")));
        out.push((
            "in_list id".into(),
            filter(kind, "parent_id", "01890000-0000-7000-8000-000000000001"),
        ));
        out.push(("in_list title".into(), filter(kind, "parent_id", "Work")));
        out.push((
            "parent_task id".into(),
            filter(kind, "parent_id", "01890000-0000-7000-8000-000000000001"),
        ));
        out.push((
            "parent_task title".into(),
            filter(kind, "parent_id", "Trip"),
        ));
        out.push((
            "about_person id".into(),
            filter(kind, "about_person", "01890000-0000-7000-8000-000000000001"),
        ));
        out.push((
            "about_person title".into(),
            filter(kind, "about_person", "Ada"),
        ));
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
        "measurement" => Boundary {
            stamp: Stamp::Text("2026-11-04".into()),
            key: b"2026-11-04:steps".to_vec(),
        },
        "budget" => Boundary {
            stamp: Stamp::Text("2026-11".into()),
            key: format!("{}/2026-11/USD", "03".repeat(16)).into_bytes(),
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

fn event_statements() -> Vec<(&'static str, Compiled)> {
    let kind = KINDS.iter().find(|k| k.id == "event").expect("events");
    let dated = filter(kind, "starts", "2026-11-04");
    let mut upcoming = filter(kind, "upcoming", "2026-11-04T09:00");
    upcoming.fields.extend(filter(kind, "title", "x").fields);
    let titled = filter(kind, "title", "x");
    let first = || "2026-11-04".to_owned();
    let single = |descending| EventRows::Single {
        descending,
        limit: 1001,
    };
    [
        ("once on a day", &dated, single(false)),
        ("once upcoming", &upcoming, single(true)),
        ("series", &titled, EventRows::Series { limit: 500 }),
        (
            "ongoing short",
            &titled,
            EventRows::OngoingShort {
                low: "2026-10-28".to_owned(),
                first: first(),
            },
        ),
        (
            "ongoing long",
            &titled,
            EventRows::OngoingLong { first: first() },
        ),
    ]
    .into_iter()
    .map(|(label, predicate, rows)| (label, event_rows(predicate, &rows).expect("an event read")))
    .collect()
}

fn child_statements() -> Vec<(&'static str, Compiled)> {
    let kind = KINDS.iter().find(|k| k.id == "task").expect("tasks");
    let under = filter(kind, "parent_id", "01890000-0000-7000-8000-000000000001");
    let m = matched(&under).expect("a task read");
    vec![
        ("children", child_rows(&under, 1001).expect("children")),
        ("children count", m.count(1001)),
        ("children ids", m.ids(1000).expect("ids")),
    ]
}

pub fn explained(connection: &Connection) -> Vec<Shape> {
    let mut out = Vec::new();
    let titles = ["Packing list".to_owned(), "Budget 2026".to_owned()];
    for (label, trashed) in [("live titles", false), ("trashed titles", true)] {
        for names in [&titles[..1], &titles[..]] {
            let compiled = named_chat_items(names, trashed);
            let plan = explain(connection, &compiled.sql, bound(&compiled))
                .unwrap_or_else(|e| panic!("{label}: {e}\n{}", compiled.sql));
            out.push(Shape {
                kind: "entity",
                label: label.to_owned(),
                shape: format!("{label} ({})", names.len()),
                sql: compiled.sql,
                plan,
            });
        }
    }
    for (label, compiled) in child_statements() {
        let plan = explain(connection, &compiled.sql, bound(&compiled))
            .unwrap_or_else(|e| panic!("task {label}: {e}\n{}", compiled.sql));
        out.push(Shape {
            kind: "task",
            label: label.to_owned(),
            shape: label.to_owned(),
            sql: compiled.sql,
            plan,
        });
    }
    for (label, compiled) in event_statements() {
        let plan = explain(connection, &compiled.sql, bound(&compiled))
            .unwrap_or_else(|e| panic!("event {label}: {e}\n{}", compiled.sql));
        out.push(Shape {
            kind: "event",
            label: label.to_owned(),
            shape: label.to_owned(),
            sql: compiled.sql,
            plan,
        });
    }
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
