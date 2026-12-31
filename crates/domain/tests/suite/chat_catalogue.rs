//! THE MODEL'S KINDS AND ACTIONS, held to the vault: every table and column a chat kind names
//! exists in the founded file, every enum is the vault's own list, and every name the model says
//! an action's input under is a field of that input.

use crate::common;

use std::collections::BTreeSet;

use centraid_domain::chat::{ChatKind, KINDS as CHAT_KINDS};
use centraid_domain::{ACTIONS, KINDS};
use common::World;
use rusqlite::{Connection, OpenFlags};

fn connection(world: &World) -> Connection {
    Connection::open_with_flags(world.vault.path(), OpenFlags::SQLITE_OPEN_READ_ONLY)
        .expect("a file")
}

fn columns(connection: &Connection, table: &str) -> BTreeSet<String> {
    connection
        .prepare(&format!("PRAGMA table_xinfo({table})"))
        .expect("a pragma")
        .query_map([], |row| row.get::<_, String>(1))
        .expect("rows")
        .map(Result::unwrap)
        .collect()
}

/// The words a CHECK list or a lookup table allows for `table.column`.
fn allowed(connection: &Connection, table: &str, column: &str) -> Option<BTreeSet<String>> {
    let lookup = match (table, column) {
        ("rule", "match_mode") => {
            Some("SELECT code FROM vocab WHERE domain = 'rule_match_mode'".to_owned())
        }
        ("account", "type") => {
            Some("SELECT code FROM vocab WHERE domain = 'account_type'".to_owned())
        }
        ("locker_item", "type") => {
            Some("SELECT code FROM vocab WHERE domain = 'locker_type'".to_owned())
        }
        ("measurement", "metric") => Some("SELECT code FROM health_metric".to_owned()),
        ("event", "status") => {
            Some("SELECT code FROM vocab WHERE domain = 'event_status'".to_owned())
        }
        ("txn", "status") => Some("SELECT code FROM vocab WHERE domain = 'txn_status'".to_owned()),
        _ => None,
    };
    if let Some(lookup) = lookup {
        return Some(
            connection
                .prepare(&lookup)
                .expect("a lookup")
                .query_map([], |row| row.get::<_, String>(0))
                .expect("rows")
                .map(Result::unwrap)
                .collect(),
        );
    }
    let sql: String = connection
        .query_row(
            "SELECT sql FROM sqlite_schema WHERE name = ?1",
            [table],
            |row| row.get(0),
        )
        .expect("a table");
    let start = sql.find(&format!("{column} "))?;
    let rest = &sql[start..];
    let line = rest.lines().next()?;
    let list = line.split_once("IN (")?.1.split_once(')')?.0;
    Some(
        list.split(',')
            .map(|word| word.trim().trim_matches('\'').to_owned())
            .collect(),
    )
}

#[test]
fn owner_targets_match_the_vault_and_non_owning_links_keep_their_roles() {
    use centraid_domain::action::{ReferenceRole, reference, slot_prompt};
    use centraid_vault::lookups::Kind;
    use centraid_vault::views::{ColType, table_from_kind};

    for view in CHAT_KINDS {
        let Some(kind) = Kind::parse(view.id) else {
            continue;
        };
        let table = table_from_kind(view);
        let owner = table.columns.iter().find(|c| c.name == "parent_id");
        if kind.parent_kinds().is_empty() {
            assert!(owner.is_none(), "{}", view.id);
        } else {
            assert_eq!(
                owner.unwrap().ty,
                ColType::LinkRef(kind.parent_kinds()),
                "{}",
                view.id
            );
        }
    }
    let targets = |op, field| reference(op, field).unwrap().targets;
    assert_eq!(targets("task.add", "parent_id"), ["task_list", "task"]);
    assert_eq!(targets("note.add", "parent_id"), ["notebook"]);
    assert_eq!(targets("document.add", "parent_id"), ["folder"]);
    assert_eq!(
        targets("document.add/file", "parent_id"),
        Kind::Document.parent_kinds()
    );
    assert_eq!(targets("goal.add", "parent_id"), ["account"]);
    assert_eq!(targets("event.add", "parent_id"), ["calendar"]);
    assert_eq!(targets("transaction.split", "category_id"), ["category"]);
    assert_eq!(targets("task", "list_id"), ["task_list"]);
    assert_eq!(targets("person", "list_id"), ["list"]);
    assert_eq!(slot_prompt("note", "parent_id"), "Which notebook?");
    for (op, field, role) in [
        ("note.add", "parent_id", ReferenceRole::Owner),
        ("task.add", "section_id", ReferenceRole::Section),
        ("person", "list_id", ReferenceRole::Edge),
        ("touch.add", "people", ReferenceRole::Members),
        ("transaction.add", "account_id", ReferenceRole::ForeignKey),
    ] {
        assert_eq!(reference(op, field).unwrap().role, role);
    }
    assert!(reference("task.add", "title").is_none());
}

#[test]
fn every_table_and_column_a_chat_kind_names_is_in_the_founded_vault() {
    let world = World::new("chat-sources");
    let connection = connection(&world);
    let mut problems = Vec::new();
    for kind in CHAT_KINDS {
        let known = columns(&connection, kind.table);
        if known.is_empty() {
            problems.push(format!("{}: no table {}", kind.id, kind.table));
        }
        if !known.contains(kind.pk) {
            problems.push(format!("{}: no key {}.{}", kind.id, kind.table, kind.pk));
        }
        let mut sources = vec![("name", kind.name_source)];
        sources.extend(kind.date.map(|(_, source)| ("date", source)));
        sources.extend(kind.fields.iter().map(|field| (field.name, field.source)));
        for (what, (table, column)) in sources {
            if !columns(&connection, table).contains(column) {
                problems.push(format!("{}.{what}: no column {table}.{column}", kind.id));
            }
        }
        for field in kind.fields {
            if field.kind != "enum" {
                continue;
            }
            let (table, column) = field.source;
            let vault: BTreeSet<String> = field
                .values
                .iter()
                .map(|value| (*value).to_owned())
                .collect();
            match allowed(&connection, table, column) {
                Some(list)
                    if matches!(field.source, ("measurement", "metric") | ("txn", "status")) =>
                {
                    if !vault.is_subset(&list) {
                        problems.push(format!(
                            "{}.{}: {vault:?} is not within {list:?}",
                            kind.id, field.name
                        ));
                    }
                }
                Some(list) => {
                    if vault != list {
                        problems.push(format!(
                            "{}.{}: {vault:?} is not the vault's {list:?}",
                            kind.id, field.name
                        ));
                    }
                }
                None => problems.push(format!(
                    "{}.{}: no list to hold the enum to",
                    kind.id, field.name
                )),
            }
            let models: BTreeSet<&str> = field.values.iter().copied().collect();
            if models.len() != field.values.len() {
                problems.push(format!("{}.{}: a word is said twice", kind.id, field.name));
            }
        }
    }
    assert!(problems.is_empty(), "{problems:#?}");
}

#[test]
fn every_chat_kind_is_an_entity_kind_or_a_table_with_no_kind_of_its_own() {
    let entity: BTreeSet<&str> = KINDS.iter().map(|kind| kind.id).collect();
    let ids: BTreeSet<&str> = CHAT_KINDS.iter().map(|kind| kind.id).collect();
    assert_eq!(ids.len(), CHAT_KINDS.len(), "a chat kind is declared twice");
    let apps: BTreeSet<&str> = CHAT_KINDS.iter().map(|kind| kind.app).collect();
    assert_eq!(apps.len(), 9, "the nine apps own chat kinds: {apps:?}");
    for kind in CHAT_KINDS {
        let own = |kind: &ChatKind| matches!(kind.id, "measurement" | "budget" | "rule");
        assert!(
            entity.contains(kind.id) || own(kind),
            "{}: `{}` is neither an entity kind nor a table of its own",
            kind.id,
            kind.id
        );
        for link in kind.links {
            assert!(
                ids.contains(link.kind),
                "{} links to {}, which is not a chat kind",
                kind.id,
                link.kind
            );
        }
    }
}

#[test]
fn record_writes_use_the_catalogued_name_and_primary_key() {
    for kind in CHAT_KINDS {
        for action in ACTIONS.iter().filter(|action| {
            action.kind == kind.id && matches!(action.verb, "add" | "log" | "edit")
        }) {
            let has = |field: &str| action.input.iter().any(|f| f.name == field);
            if kind.pk == "id" {
                assert!(has(kind.pk), "{}: missing {}", action.name(), kind.pk);
            }
            if action.command == "measurement.edit" {
                assert!(
                    action
                        .input
                        .iter()
                        .any(|f| f.name == "id" && f.required && !f.minted)
                );
                assert!(has("at") && !has("metric") && !has("day"));
            } else if kind.name_source.0 == kind.table && kind.name_source.1 != kind.pk {
                assert!(
                    has(kind.name_source.1),
                    "{}: missing {}",
                    action.name(),
                    kind.name_source.1
                );
            }
            if kind.name_source == ("entity", "title") {
                assert!(
                    !has("name"),
                    "{}: the entity title must be called title",
                    action.name()
                );
            }
        }
    }
}

#[test]
fn every_name_the_model_says_belongs_to_a_field_of_the_input() {
    for action in ACTIONS {
        let Some(say) = action.says() else {
            continue;
        };
        let fields: BTreeSet<&str> = action.input.iter().map(|field| field.name).collect();
        for field in centraid_domain::chat::write_fields(&action.name()) {
            assert!(!field.name.ends_with("_minor"));
            assert!(
                fields.contains(field.name),
                "{}.{} must use its command's field name",
                action.name(),
                field.name
            );
        }
        for (field, json) in say.fixed.iter().chain(say.filled) {
            assert!(
                fields.contains(field),
                "{}: `{field}` is not an input field",
                action.name()
            );
            serde_json::from_str::<serde_json::Value>(json)
                .unwrap_or_else(|error| panic!("{}.{field}: {error}", action.name()));
        }
    }
}

#[test]
fn chat_capabilities_are_unique_and_only_bind_public_inputs() {
    use centraid_domain::{action::SemanticType, chat};
    let mut operations = BTreeSet::new();
    for action in chat::writes() {
        assert!(operations.insert(&action.op), "duplicate {}", action.op);
        let mut public = BTreeSet::new();
        for field in &action.fields {
            assert!(
                public.insert(field.name),
                "{} repeats {}",
                action.op,
                field.name
            );
            assert!(
                action
                    .decl
                    .input
                    .iter()
                    .any(|f| f.name == field.name && !f.screen && !f.minted),
                "{}.{} has no public input",
                action.op,
                field.name
            );
            if field.ty == SemanticType::Money {
                assert_eq!(field.unit, Some("major"), "{}.{}", action.op, field.name);
            }
            if let SemanticType::Enum(options) = field.ty {
                assert!(
                    !options.is_empty(),
                    "{}.{} has no choices",
                    action.op,
                    field.name
                );
            }
        }
    }
    for kind in chat::kinds() {
        let fields = kind.fields();
        let mut names = BTreeSet::new();
        for field in &fields {
            assert!(
                names.insert(field.name),
                "{} repeats {}",
                kind.id,
                field.name
            );
            assert!(field.read.is_some() || field.add.is_some() || field.edit.is_some());
            if (kind.id == "account" && field.name == "balance")
                || matches!(
                    field.name,
                    "spent" | "remaining" | "repeating" | "last_touch_at"
                )
            {
                assert!(
                    field.read.is_some() && field.add.is_none() && field.edit.is_none(),
                    "{}.{} is calculated",
                    kind.id,
                    field.name
                );
            }
        }
        for (verb, action) in [("add", kind.add), ("edit", kind.edit)] {
            if let Some(action) = action {
                assert_eq!(action.op, format!("{}.{verb}", kind.id));
                for input in &action.fields {
                    let field = fields
                        .iter()
                        .find(|f| f.name == input.name)
                        .expect("exposed field");
                    let bound = if verb == "add" {
                        assert_eq!(field.required_on_add(), input.required);
                        field.add
                    } else {
                        field.edit
                    };
                    assert!(bound.is_some_and(|other| std::ptr::eq(other, input)));
                }
            }
        }
    }
}

#[test]
fn every_declared_chat_write_and_only_those_writes_reach_the_planner() {
    use centraid_domain::{action::Planner, chat};
    let expected = ACTIONS
        .iter()
        .filter(|a| a.planner == Planner::Write)
        .map(centraid_domain::action::ActionDecl::name)
        .collect::<BTreeSet<_>>();
    let actual = chat::writes()
        .iter()
        .map(|a| a.op.clone())
        .collect::<BTreeSet<_>>();
    assert_eq!(actual, expected);
    for action in chat::writes() {
        assert_eq!(action.op, action.decl.name());
        assert_eq!(action.op.split('/').next(), Some(action.decl.command));
    }
}

#[test]
fn chat_displays_a_notes_first_line_without_making_it_the_edited_title() {
    use centraid_domain::{apps::notes, chat_query, read::Args};
    let world = World::new("note-display");
    let conn = connection(&world);
    for title in ["", "Packing", "My trip"] {
        let id = world.made(
            "note.add",
            serde_json::json!({"title":title,"body":"# Packing\nMap"}),
        );
        let key = centraid_vault::id::parse_id_bytes(&id).unwrap();
        let (_, query) = chat_query::card("note", key.to_vec(), None).unwrap();
        let display: String = conn
            .query_row(&query.sql, rusqlite::params![key, "note"], |r| r.get(0))
            .unwrap();
        assert_eq!(display, if title.is_empty() { "Packing" } else { title });
        let detail = world
            .reader()
            .run(&notes::BY_ID, &Args::new().text("id", &id))
            .unwrap();
        assert_eq!(detail.rows[0].title, title);
    }
}

#[test]
fn file_search_words_are_editable_only_when_the_whole_text_document_is_present() {
    use centraid_domain::{apps::docs, read::Args};
    let world = World::new("document-text");
    for (i, (media, size, words, body)) in [
        ("text/plain", 3, "One", Some("One")),
        ("text/markdown", 5, "# One", Some("# One")),
        ("text/plain", 9, "One", None),
        ("application/pdf", 3, "One", None),
        ("application/octet-stream", 3, "One", None),
    ]
    .into_iter()
    .enumerate()
    {
        let id=world.made("document.add",serde_json::json!({"title":"Trip","blob":format!("{:064x}",i+1),"size":size,"media_type":media,"extracted_text":words}));
        let detail = world
            .reader()
            .run(&docs::BY_ID, &Args::new().text("id", &id))
            .unwrap();
        let doc = &detail.rows[0];
        assert_eq!(doc.search_text.as_deref(), Some(words));
        assert_eq!(doc.editable_body(), body, "{media}");
    }
}

#[test]
fn every_read_operation_declares_a_source_and_an_executable_shape() {
    use centraid_domain::chat::{self, ColumnSource, ReadScope};
    let world = World::new("chat-read-sources");
    let conn = connection(&world);
    for table in chat::kinds().iter().filter_map(|kind| kind.table.as_ref()) {
        if let ReadScope::Search(kinds) = &table.scope {
            assert!(!kinds.is_empty());
            for key in kinds {
                assert!(
                    *key == "place" || CHAT_KINDS.iter().any(|k| k.id == *key && k.app != "locker")
                );
            }
        }
        for column in &table.columns {
            match column.source {
                ColumnSource::Stored((source, name)) => {
                    assert!(
                        columns(&conn, source).contains(name),
                        "{}.{} references {source}.{name}",
                        table.name,
                        column.name
                    );
                }
                ColumnSource::Computed(name) => assert!(!name.trim().is_empty()),
            }
            for group in column.groups {
                assert!(table.supports(Some(group.op), group.field, None, None));
                assert!(table.supports(
                    Some(group.op),
                    group.field,
                    Some(&column.name),
                    Some(group.order())
                ));
            }
        }
    }
}
