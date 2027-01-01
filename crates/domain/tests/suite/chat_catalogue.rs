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
        ("contact_point", "kind") => {
            Some("SELECT code FROM vocab WHERE domain = 'contact_point_kind'".to_owned())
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
        let Some(say) = action.says() else {
            continue;
        };
        assert_eq!(action.chat_fixed, say.fixed);
        assert_eq!(action.chat_filled, say.filled);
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
fn every_write_input_has_exactly_one_source_and_only_arguments_are_public() {
    use centraid_domain::action::ChatInput::{
        AppOnly, Argument, Ask, Defaulted, Precondition, Provenance, Selection,
    };
    use centraid_domain::action::{SemanticType, Target};
    use centraid_domain::chat::{self, ArgumentRule};

    let mut asked = BTreeSet::new();
    let mut defaulted = BTreeSet::new();
    let mut intervals = BTreeSet::new();
    for action in chat::writes() {
        let op = action.op.as_str();
        for input in action.decl.input {
            let key = input.name;
            let fixed = action
                .decl
                .chat_fixed
                .iter()
                .filter(|(k, _)| *k == key)
                .count();
            let sources = fixed
                + usize::from(input.minted)
                + usize::from(input.screen)
                + usize::from(input.chat.is_some());
            assert_eq!(sources, 1, "{op}.{key} needs exactly one input policy");
            assert_eq!(
                input.chat == Some(Precondition),
                key.starts_with("expected_") && !input.screen,
                "{op}.{key}"
            );
            assert_eq!(
                input.chat == Some(Selection),
                key == "ids" && !input.required,
                "{op}.{key}"
            );
            let public = chat::write_field(op, key);
            let required = match input.chat {
                Some(Argument) => input.required,
                Some(Ask) => {
                    assert!(!input.required, "{op}.{key}");
                    if key == "id" {
                        assert_eq!(action.decl.target, Target::Set, "{op}");
                    } else {
                        asked.insert((op, key));
                    }
                    true
                }
                Some(Defaulted) => {
                    assert!(input.required, "{op}.{key}");
                    defaulted.insert((op, key));
                    false
                }
                Some(Precondition | Provenance | Selection | AppOnly) | None => {
                    assert!(public.is_none(), "{op}.{key} must stay private");
                    assert!(!input.accepts_interval);
                    continue;
                }
            };
            let field = public.unwrap_or_else(|| panic!("missing {op}.{key}"));
            assert_eq!(field.required, required, "{op}.{key}");
            assert_eq!(Some(field.ty), input.semantic, "{op}.{key}");
            assert_eq!(field.unit, input.unit, "{op}.{key}");
            assert_eq!(field.ty == SemanticType::Money, input.money, "{op}.{key}");
            if chat::accepts_interval(op, key) {
                assert!(matches!(
                    field.ty,
                    SemanticType::Date | SemanticType::DateTime
                ));
                intervals.insert((op, key));
            }
        }
        match chat::argument_rule(op) {
            ArgumentRule::Required => assert!(!matches!(op, "task.add" | "budget.set")),
            ArgumentRule::Standalone(key) => {
                assert_eq!((op, key), ("task.add", "due"));
                assert!(!chat::write_field(op, key).unwrap().required);
            }
            ArgumentRule::AtLeastOne(keys) => {
                assert_eq!(op, "budget.set");
                assert_eq!(keys, ["amount", "carry"]);
                assert!(
                    keys.iter()
                        .all(|key| !chat::write_field(op, key).unwrap().required)
                );
            }
        }
    }
    assert_eq!(
        asked,
        BTreeSet::from([
            ("person.add_note", "title"),
            ("transaction.add", "title"),
            ("rule.add", "category_id"),
        ])
    );
    assert_eq!(
        defaulted,
        BTreeSet::from([
            ("transaction.add", "account_id"),
            ("transaction.add", "posted_on"),
            ("checkpoint.add", "day"),
            ("measurement.clear", "day"),
        ])
    );
    assert_eq!(
        intervals,
        BTreeSet::from([
            ("task.edit", "due"),
            ("event.edit", "starts"),
            ("event.edit", "ends"),
            ("event.add", "ends"),
        ])
    );
}

#[test]
fn restricted_commands_and_private_fields_never_become_planner_arguments() {
    use centraid_domain::action::{Confirm, Handoff};
    use centraid_domain::chat;
    let mut open = BTreeSet::new();
    for action in chat::writes() {
        let op = action.op.as_str();
        let decl = action.decl;
        assert_ne!(decl.confirm, Confirm::Owner, "{op}");
        assert!(
            !matches!(
                decl.kind,
                "locker"
                    | "locker_item"
                    | "edge"
                    | "link"
                    | "follow"
                    | "history"
                    | "concept"
                    | "widget"
            ),
            "{op}"
        );
        match decl.handoff() {
            Some(Handoff::PickFile | Handoff::OwnerCheck | Handoff::Reveal) => {
                panic!("{op} requires the app")
            }
            Some(Handoff::Open) => {
                open.insert(op);
            }
            Some(Handoff::Destructive) => assert_eq!(decl.confirm, Confirm::Outlined, "{op}"),
            None => {}
        }
        assert!(
            !["import", "export", "asset_", "reorder_"]
                .iter()
                .any(|p| decl.verb.starts_with(p)),
            "{op}"
        );
        assert!(
            !matches!(
                decl.verb,
                "restore_version"
                    | "confirm_match"
                    | "dismiss_match"
                    | "reconsider_match"
                    | "mark_gone"
                    | "keep_here"
                    | "set_avatar"
                    | "organize"
                    | "edit_occurrence"
            ),
            "{op}"
        );
        assert!(
            !matches!(
                op,
                "photo.add"
                    | "document.replace"
                    | "person.save"
                    | "event.add/ics"
                    | "event.split"
                    | "account.edit/currency"
                    | "task.edit/reschedule"
                    | "person.edit/cadence"
            ),
            "{op}"
        );
        for field in &action.fields {
            let key = field.name;
            assert!(!key.starts_with("expected_"), "{op}.{key}");
            assert!(
                !matches!(
                    key,
                    "sealed"
                        | "mentions"
                        | "lat"
                        | "lon"
                        | "location_lat"
                        | "location_lon"
                        | "location_proximity"
                        | "location_radius_m"
                        | "preserve_exact"
                        | "check_number"
                        | "value_date"
                        | "phonetic"
                        | "sort_name"
                        | "attachments"
                        | "availability"
                        | "busy"
                        | "timing"
                        | "zone"
                        | "offset_min"
                        | "edit_params"
                        | "edited_from"
                        | "anchor"
                        | "position"
                        | "reminders"
                        | "defer_collect"
                        | "limit"
                        | "external_ref"
                        | "arrived_via"
                        | "arrived_label"
                        | "recorded_by"
                        | "action_json"
                        | "original_amount"
                        | "original_currency"
                        | "exercises"
                ),
                "{op}.{key}"
            );
            assert!(
                !matches!(
                    (op, key),
                    (
                        "entity.empty_trash",
                        "after" | "due_only" | "kinds" | "with_kind"
                    ) | ("note.edit", "body")
                        | ("note.add" | "note.edit", "format" | "properties")
                        | ("task.reopen", "next_id" | "next_due")
                        | ("task.add" | "task.edit", "done_at" | "scheduled_on")
                        | ("touch.edit", "append")
                        | ("person.save_contact_point", "point_id")
                        | ("person.add_note", "note_id")
                        | (
                            "person.add" | "person.edit",
                            "form" | "prefix" | "suffix" | "middle" | "list_id"
                        )
                        | ("rule.add" | "rule.edit", "scope" | "min" | "max")
                        | ("transaction.add" | "transaction.edit", "status" | "splits")
                        | (
                            "measurement.add" | "measurement.clear",
                            "person_id" | "value2" | "context" | "sleep_on"
                        )
                        | ("event.add_guest", "organizer" | "status" | "role")
                        | ("rule.add", "enabled")
                        | ("task.edit", "starred" | "parent_id")
                ),
                "{op}.{key}"
            );
        }
    }
    assert_eq!(
        open,
        BTreeSet::from([
            "transaction.link_transfer",
            "place.add",
            "place.edit",
            "person.add_date",
            "person.add_relationship",
            "person.save_contact_point",
            "touch.edit",
        ])
    );
}

#[test]
fn write_choices_over_text_properties_are_backed_by_vault_vocabulary() {
    use centraid_domain::action::{SemanticType, Ty};
    use centraid_domain::chat;
    use centraid_vault::lookups::{
        AccountType, CHAT_HEALTH_METRICS, DAILY_HEALTH_METRICS, Kind, PersonDateKind,
    };
    let world = World::new("write-vocabulary");
    let conn = connection(&world);
    for action in chat::writes() {
        for field in &action.fields {
            let SemanticType::Enum(options) = field.ty else {
                continue;
            };
            let source = action
                .decl
                .input
                .iter()
                .find(|i| i.name == field.name)
                .unwrap();
            if matches!(source.ty, Ty::OneOf(_) | Ty::NullableOneOf(_)) {
                continue;
            }
            let op = action.op.as_str();
            match (op, field.name) {
                ("account.add" | "account.edit", "type") => assert_eq!(options, AccountType::CODES),
                ("person.add_date", "kind") => assert_eq!(options, PersonDateKind::CODES),
                ("measurement.add", "metric") => assert_eq!(options, CHAT_HEALTH_METRICS),
                ("measurement.clear", "metric") => assert_eq!(options, DAILY_HEALTH_METRICS),
                ("entity.empty_trash", "kind") => {
                    assert_eq!(
                        options,
                        [
                            "task",
                            "note",
                            "document",
                            "photo",
                            "person",
                            "transaction",
                            "account"
                        ]
                    );
                    assert!(options.iter().all(|kind| Kind::parse(kind).is_some()));
                }
                ("person.save_contact_point", "kind") => {
                    let vocabulary = allowed(&conn, "contact_point", "kind").unwrap();
                    assert_eq!(
                        options.iter().copied().collect::<BTreeSet<_>>(),
                        vocabulary.iter().map(String::as_str).collect()
                    );
                }
                _ => panic!("missing vault vocabulary for {op}.{}", field.name),
            }
        }
    }
}

#[test]
fn write_references_resolve_to_declared_kinds_or_typed_relationships() {
    use centraid_domain::action::{SemanticType, reference};
    use centraid_domain::chat;
    use centraid_vault::lookups::Kind;
    for action in chat::writes() {
        for field in &action.fields {
            if !matches!(
                field.ty,
                SemanticType::EntityRef | SemanticType::SetRef | SemanticType::RefList(_)
            ) {
                continue;
            }
            let Some(link) = reference(&action.op, field.name) else {
                assert!(
                    matches!(action.decl.kind, "entity" | "flag" | "tag") && field.name == "id",
                    "{}.{}",
                    action.op,
                    field.name
                );
                continue;
            };
            assert!(!link.targets.is_empty(), "{}.{}", action.op, field.name);
            for &kind in link.targets {
                assert!(
                    Kind::parse(kind).is_some() || matches!(kind, "rule" | "task_section"),
                    "{}.{}: {kind}",
                    action.op,
                    field.name
                );
            }
        }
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
