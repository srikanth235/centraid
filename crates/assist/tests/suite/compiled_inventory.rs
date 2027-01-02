use std::collections::{BTreeMap, BTreeSet};

use centraid_assist::gbnf::compile_gbnf;
use centraid_assist::lex::LexedTurn;
use centraid_assist::manifest::{FieldType, compiled_manifest};
use centraid_assist::parse::{parse_statement, validate_statement};
use centraid_assist::prompt::render_static_prefix;
use centraid_assist::schema::AssistSchema;
use centraid_domain::chat::{FilterOps, kinds, writes};
use centraid_domain::chat_dialect::{select_cols, select_where};

fn accepted(text: &str) -> bool {
    let statement = parse_statement(text).unwrap_or_else(|err| panic!("{text}: {err}"));
    validate_statement(&statement, AssistSchema::compiled()).is_ok()
}

#[test]
fn ledger_names_match_the_vault_for_reads_and_writes() {
    let view = centraid_domain::chat::KINDS
        .iter()
        .find(|kind| kind.id == "txn")
        .unwrap();
    assert_eq!(view.table, view.id);
    assert_eq!(view.name, "transaction");
    assert!(accepted(&select_cols("*", view.id)));
    assert!(accepted(
        "do(txn.add(title='Sample', amount=12.30, flow=out))"
    ));
    assert!(accepted("do(txn.edit(id=ref('Sample'), title='Example'))"));
    assert!(!accepted(
        "do(transaction.add(title='Sample', amount=12.30, flow=out))"
    ));
    assert!(
        !centraid_domain::ACTIONS
            .iter()
            .any(|action| action.command.starts_with("transaction."))
    );
}

#[test]
fn owners_are_typed_and_activity_kinds_are_filterable() {
    assert!(!accepted(&select_where(
        "*",
        "task_list",
        "parent_id IS NOT NULL"
    )));
    for child in [
        "task", "note", "document", "event", "photo", "folder", "notebook", "category",
    ] {
        assert!(
            accepted(&select_where("*", child, "parent_id IS NOT NULL")),
            "{child}"
        );
    }
    assert!(accepted(&select_where("*", "workout", "kind = 'Run'")));
    assert!(!accepted(&select_where("*", "workout", "type = 'Run'")));
    assert!(accepted(
        "do(note.add(title='Check', parent_id=ref('Plans')))"
    ));
    assert!(!accepted(
        "do(note.add(title='Check', notebook_id=ref('Plans')))"
    ));
}

#[test]
fn compiled_manifest_and_parser_use_only_the_catalogue_names() {
    let schema = AssistSchema::compiled();
    let manifest = compiled_manifest();
    assert_eq!(manifest.actions, schema.actions);
    assert_eq!(manifest.actions.len(), writes().len());
    assert_eq!(
        schema.tables.len(),
        kinds().iter().filter(|k| k.table.is_some()).count()
    );
    assert_eq!(
        manifest.reads.len(),
        schema.tables.iter().filter(|t| t.name != "vault").count()
    );

    for table in &schema.tables {
        let kind = kinds().iter().find(|k| k.id == table.name).unwrap();
        assert_eq!(schema.table(kind.id).unwrap().name, kind.id);
        let source = kind.table.as_ref().unwrap();
        assert_eq!(source.columns.len(), table.columns.len());
        if table.name != "vault" {
            let read = manifest.read(kind.id).unwrap();
            assert_eq!(read.fields.len(), table.columns.len());
            for (field, col) in read.fields.iter().zip(&table.columns) {
                assert_eq!(field.name, col.name);
                assert_eq!(field.field_type, FieldType::from(col.ty));
                assert!(!field.required);
            }
        }
        let select = |column: &str| {
            if table.records() {
                select_cols(column, kind.id)
            } else {
                select_where(column, kind.id, "about('Plans')")
            }
        };
        for (a, b) in table.columns.iter().zip(&source.columns) {
            assert_eq!((&a.name, a.ty, a.unit), (&b.name, b.ty, b.unit));
            assert!(!a.name.ends_with("_minor"));
            assert!(accepted(&select(&a.name)));
            assert!(!accepted(&select(&format!("bogus_{}", a.name))));
        }
        assert!(!accepted(&select_cols("*", &format!("bogus_{}", kind.id))));
    }
    assert!(!accepted(&select_cols("*", "vault")));
}

#[test]
fn every_write_validates_with_its_exact_command_and_field_names() {
    let schema = AssistSchema::compiled();
    for (action, card) in writes().iter().zip(&schema.actions) {
        assert_eq!(card.op, action.decl.name());
        assert_eq!(action.op, card.op);
        assert_eq!(card.command, action.decl.command);
        assert_eq!(action.fields.len(), card.fields.len());
        let mut args = Vec::new();
        for (source, field) in action.fields.iter().zip(&card.fields) {
            assert_eq!(field.name, source.name);
            assert_eq!(field.required, source.required);
            assert_eq!(field.field_type, FieldType::from(source.ty));
            assert!(!field.name.ends_with("_minor"));
            assert!(
                action
                    .decl
                    .input
                    .iter()
                    .any(|i| i.name == field.name && !i.screen && !i.minted),
                "{}.{}",
                card.op,
                field.name
            );
            let example = match &field.field_type {
                FieldType::Date => "at('today')",
                FieldType::Bool => "true",
                FieldType::Number | FieldType::Money => "1",
                FieldType::Enum(values) => values[0].as_str(),
                FieldType::TextList(_) => "['Example']",
                FieldType::RefList(_) => "[ref('Sample')]",
                FieldType::Splits(_) => "[{category_id=ref('Sample'), amount=1, flow=out}]",
                FieldType::Set | FieldType::EntityRef => "ref('Sample')",
                _ => "'Example'",
            };
            args.push(format!("{}={example}", field.name));
        }
        if card.op == "measurement.add" {
            let mixed = format!("do({}({}))", card.op, args.join(", "));
            assert!(!accepted(&mixed), "{mixed}");
            let timed = mixed
                .replace("metric=steps", "metric=weight_kg")
                .replace(", day=at('today')", "");
            assert!(accepted(&timed), "{timed}");
            assert!(!accepted(&timed.replace("at=at(", "bogus_at=at(")));
            args.retain(|arg| !arg.starts_with("at="));
        }
        let call = format!("do({}({}))", card.op, args.join(", "));
        assert!(accepted(&call), "{call}");
        assert!(!accepted(&call.replacen("do(", "do(bogus_", 1)));
        for (idx, arg) in args.iter().enumerate() {
            let mut invalid = args.clone();
            invalid[idx] = format!("bogus_{arg}");
            let text = format!("do({}({}))", card.op, invalid.join(", "));
            assert!(!accepted(&text), "{text}");
        }
        if let Some(kind) = kinds().iter().find(|k| {
            [k.add, k.edit]
                .into_iter()
                .flatten()
                .any(|a| a.op == card.op)
        }) {
            for field in kind.fields() {
                if !card.fields.iter().any(|slot| slot.name == field.name) {
                    let mut invalid = args.clone();
                    invalid.push(format!("{}=1", field.name));
                    let text = format!("do({}({}))", card.op, invalid.join(", "));
                    assert!(!accepted(&text), "{text}");
                }
            }
        }
    }
    for (column, table) in [
        ("*", "tasks"),
        ("*", "transaction"),
        ("name", "person"),
        ("posted", "txn"),
        ("amount_minor", "txn"),
        ("last_contacted", "person"),
    ] {
        let query = select_cols(column, table);
        assert!(!accepted(&query), "{query}");
    }
    for alias in [
        "do(transaction.edit(id=ref('Sample'), title='Example'))",
        "do(account.set_opening(id=ref('Sample'), opening=1))",
        "do(photo.set_place(id=ref('Sample'), place_id=ref('Sample')))",
        "do(task.edit(id=ref('Sample'), shift=interval '2 days'))",
        "do(event.edit(id=ref('Sample'), duration_min=1))",
        "do(txn.split(id=ref('Sample'), parts='Sample'))",
        "do(rule.edit(id=ref('Sample'), match='contains', text='Example'))",
    ] {
        assert!(!accepted(alias), "{alias}");
    }
}

type Inventory<'a> = BTreeMap<String, BTreeSet<(&'a str, bool)>>;

fn unpack(signature: &str) -> impl Iterator<Item = (&str, bool)> {
    signature.split(',').filter(|s| !s.is_empty()).map(|word| {
        let name = word
            .trim_start_matches('*')
            .split([':', '['])
            .next()
            .unwrap();
        (name, word.starts_with('*'))
    })
}

#[test]
fn compact_prompt_declares_exactly_the_read_add_edit_and_operation_fields() {
    let mut expected = Inventory::new();
    for kind in kinds() {
        if let Some(table) = &kind.table {
            let columns = table
                .columns
                .iter()
                .filter(|c| c.name != "id")
                .map(|c| (c.name.as_str(), false));
            assert!(
                expected
                    .insert(kind.id.to_owned(), columns.collect())
                    .is_none()
            );
        }
    }
    for action in writes() {
        let fields = action.fields.iter().map(|f| (f.name, f.required)).collect();
        assert!(expected.insert(action.op.clone(), fields).is_none());
    }

    let mut advertised = Inventory::new();
    let prefix = render_static_prefix();
    let (_, body) = prefix.split_once("\nKINDS:\n").unwrap();
    let (kinds_sec, rest) = body.split_once("\nOPS:\n").unwrap();
    let (ops_sec, _) = rest.split_once("\nGUIDES (OPEN(\"<id>\")):\n").unwrap();
    for line in kinds_sec.lines() {
        let line = line.split(" // ").next().unwrap();
        let line = line.split(" (").next().unwrap();
        let mut parts = line.split_ascii_whitespace();
        let id = parts.next().unwrap();
        let all_caps: Vec<&str> = parts
            .next()
            .unwrap()
            .trim_matches(['[', ']'])
            .split(',')
            .map(|c| match c {
                "R" => "read",
                "A" => "add",
                "E" => "edit",
                _ => panic!("{line}"),
            })
            .collect();
        for group in parts {
            let (caps, fields): (Vec<&str>, &str) = match group.split_once(':') {
                Some((label, fields))
                    if !label.is_empty()
                        && label.bytes().all(|b| matches!(b, b'R' | b'A' | b'E')) =>
                {
                    let caps = label
                        .chars()
                        .map(|c| match c {
                            'R' => "read",
                            'A' => "add",
                            'E' => "edit",
                            _ => unreachable!(),
                        })
                        .collect();
                    (caps, fields)
                }
                _ => (all_caps.clone(), group),
            };
            for cap in caps {
                let name = match cap {
                    "read" => id.to_owned(),
                    "add" => format!("{id}.add"),
                    "edit" => format!("{id}.edit"),
                    _ => panic!("{line}"),
                };
                let slots = advertised.entry(name).or_default();
                if cap == "edit" {
                    slots.insert(("id", true));
                }
                for (field, starred) in unpack(fields) {
                    assert!(slots.insert((field, cap == "add" && starred)), "{line}");
                }
            }
        }
    }
    for line in ops_sec.lines() {
        if line.ends_with(':') {
            continue;
        }
        let line = line.split(" // ").next().unwrap();
        let (ops, rest) = line.split_once('(').unwrap();
        let (signature, _) = rest.split_once(')').unwrap();
        let unpacked: BTreeSet<_> = unpack(signature).collect();
        for op in ops.split('|') {
            assert!(
                advertised.insert(op.into(), unpacked.clone()).is_none(),
                "{op}"
            );
        }
    }
    assert_eq!(advertised, expected);
}

fn identifiers(body: &str) -> BTreeSet<&str> {
    body.split('"')
        .skip(1)
        .step_by(2)
        .filter(|word| {
            !word.is_empty() && word.bytes().all(|b| b == b'_' || b.is_ascii_alphanumeric())
        })
        .collect()
}

#[test]
fn every_grammar_branch_respects_its_own_capabilities() {
    let schema = AssistSchema::compiled();
    let grammar = compile_gbnf(schema, &LexedTurn::default(), &[], None, &[]);
    let rules: BTreeMap<_, _> = grammar
        .lines()
        .filter_map(|line| line.split_once(" ::= "))
        .collect();
    let branches = rules["table-select"].split(" | ").collect::<Vec<_>>();
    assert_eq!(branches.len(), schema.tables.len());
    for (rule, table) in branches.into_iter().zip(&schema.tables) {
        let rid = table.name.replace('_', "-");
        assert_eq!(rule, format!("select-{rid}"));
        assert!(rules[rule].contains(&format!("\" FROM {}\"", table.name)));
        for part in ["cols", "atom", "order", "group"] {
            let expected = table
                .columns
                .iter()
                .filter(|col| match part {
                    "order" => col.order.is_some(),
                    "group" => !col.groups.is_empty(),
                    "atom" => col.filter != FilterOps::None,
                    _ => col.name != "id",
                })
                .map(|col| col.name.as_str())
                .collect::<BTreeSet<_>>();
            let key = format!("{part}-{rid}");
            let body = rules.get(key.as_str()).copied().unwrap_or_default();
            let names = if part == "group" {
                body.split("\" GROUP BY \" \"")
                    .skip(1)
                    .filter_map(|s| s.split('"').next())
                    .collect()
            } else {
                identifiers(body)
            };
            assert_eq!(names, expected, "{key}");
        }
        let id_rule = format!("subq-{rid}");
        assert_eq!(
            rules.contains_key(id_rule.as_str()),
            table.columns.iter().any(|c| c.name == "id")
        );
    }

    for step in ["do-step-1", "do-step-2", "do-step-3"] {
        let branches = rules[step].split(" | ").collect::<Vec<_>>();
        assert_eq!(branches.len(), writes().len());
        for (rule, action) in branches.into_iter().zip(writes()) {
            let op = rules[rule]
                .split('"')
                .nth(1)
                .unwrap()
                .split('(')
                .next()
                .unwrap();
            assert_eq!(op, action.op);
            let fields = rules
                .iter()
                .filter(|(key, _)| {
                    key.strip_prefix(rule)
                        .is_some_and(|s| s.is_empty() || s.starts_with('-'))
                })
                .flat_map(|(_, body)| {
                    body.match_indices("\" \"=\"")
                        .map(move |(idx, _)| body[..idx].rsplit_once('"').unwrap().1)
                })
                .collect::<BTreeSet<_>>();
            assert_eq!(
                fields,
                action.fields.iter().map(|f| f.name).collect(),
                "{op}, {step}"
            );
        }
    }
}

#[test]
fn invalid_read_operations_never_reach_the_planner() {
    for (columns, from) in [
        ("*", "task GROUP BY status"),
        ("count(*)", "person GROUP BY role"),
        ("*", "rule ORDER BY position ASC"),
        ("sum(position)", "rule"),
        ("max(due)", "task"),
        ("avg(starts)", "event"),
        ("sum(created_at)", "note"),
        ("min(day)", "measurement"),
        ("sum(amount), count(*)", "txn"),
        ("title, sum(amount)", "txn GROUP BY category_id"),
        ("avg(amount)", "txn GROUP BY account_id"),
        ("count(*)", "task GROUP BY status ORDER BY priority ASC"),
        ("count(*)", "vault"),
        ("*", "note ORDER BY body DESC"),
    ] {
        let statement = select_cols(columns, from);
        assert!(!accepted(&statement), "{statement}");
    }
}
