//! THE REGISTRY TEST (L7), in the place of `crates/xtask/src/promises.rs`: the kind registry and
//! the action catalogue held to the vault's own tables and to the rules of app-plane §4, §7 and §8.
//!
//! It fails a kind missing any of §8's declarations, an action with no inverse and no
//! `outlined`/`owner` class, an action neither `Direct` nor `Handoff`, a screen-only action; and
//! (in `read_registry.rs`) the failures of a read.

use crate::common;

use std::collections::{BTreeMap, BTreeSet};

use centraid_domain::action::{
    ACTION_VERBS, ActionDecl, Chat, Confirm, Handoff, Inverse, MAX_TARGETS, SYSTEM_COMMANDS,
    SYSTEM_VERBS, Target, Ty, act,
};
use centraid_domain::chat;
use centraid_domain::kind::{Export, Footer, KindDecl, Share, Shown, Trash, Versions};
use centraid_domain::read::Shape;
use centraid_domain::{ACTIONS, KINDS, READS};
use centraid_vault::model::{KIND_SPECS, Kind};
use common::World;
use rusqlite::{Connection, OpenFlags};
use serde_json::{Value, json};

/// What the founded vault says about its kinds.
struct Facts {
    linkable: BTreeSet<String>,
    top: BTreeMap<String, bool>,
    homes: BTreeMap<String, BTreeSet<String>>,
    sourced: BTreeSet<String>,
    arrives: BTreeSet<String>,
    captured: BTreeSet<String>,
    trashable: BTreeSet<String>,
}

fn facts(world: &World) -> Facts {
    let connection =
        Connection::open_with_flags(world.vault.path(), OpenFlags::SQLITE_OPEN_READ_ONLY)
            .expect("the vault file");
    let words = |sql: &str| -> Vec<(String, String)> {
        let text = |row: &rusqlite::Row<'_>, at: usize| -> rusqlite::Result<String> {
            Ok(match row.get::<_, rusqlite::types::Value>(at)? {
                rusqlite::types::Value::Integer(number) => number.to_string(),
                rusqlite::types::Value::Text(text) => text,
                other => panic!("{other:?}"),
            })
        };
        connection
            .prepare(sql)
            .expect("a statement")
            .query_map([], |row| Ok((text(row, 0)?, text(row, 1)?)))
            .expect("rows")
            .map(Result::unwrap)
            .collect()
    };
    let mut homes: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (kind, home) in words("SELECT kind, home_kind FROM home_shape") {
        homes.entry(kind).or_default().insert(home);
    }
    let captured = words("SELECT kind, home_kind FROM home_shape WHERE kind = 'photo'")
        .into_iter()
        .map(|(_, home)| home)
        .collect();
    Facts {
        linkable: words("SELECT code, linkable FROM entity_kind WHERE linkable = 1")
            .into_iter()
            .map(|(code, _)| code)
            .collect(),
        top: words("SELECT code, may_be_top FROM entity_kind")
            .into_iter()
            .map(|(code, top)| (code, top == "1"))
            .collect(),
        homes,
        sourced: words("SELECT entity_kind, system FROM source_shape")
            .into_iter()
            .map(|(kind, _)| kind)
            .collect(),
        arrives: words("SELECT entity_kind, via FROM arrival_via_kind")
            .into_iter()
            .map(|(kind, _)| kind)
            .collect(),
        captured,
        trashable: KIND_SPECS
            .iter()
            .filter(|spec| spec.has_trash)
            .map(|spec| spec.name.to_owned())
            .collect(),
    }
}

fn ids() -> BTreeSet<&'static str> {
    KINDS.iter().map(|kind| kind.id).collect()
}

fn read_named(name: &str) -> Option<&'static centraid_domain::ReadDecl> {
    READS.iter().find(|read| read.name == name)
}

fn shown() -> Shown<'static> {
    Shown {
        noun: "note",
        title: "Dal",
        text: Some("Soak the lentils."),
    }
}

/// Everything wrong with one kind's row, as sentences. An empty answer is a kind that keeps every
/// promise of §8.
fn kind_problems(kind: &KindDecl, facts: &Facts) -> Vec<String> {
    let mut found = Vec::new();
    let mut need = |holds: bool, what: &str| {
        if !holds {
            found.push(format!("{}: {what}", kind.id));
        }
    };
    need(
        !kind.noun.trim().is_empty(),
        "P9: no noun for trash and Undo",
    );
    need(!kind.plural.trim().is_empty(), "P9: no plural for a count");
    need(!kind.app.trim().is_empty(), "no app");
    // Trash.
    let trashable = facts.trashable.contains(kind.id);
    match kind.trash {
        Trash::Listed(read) => {
            need(trashable, "P9: it lists a Trash its kind does not have");
            match read_named(read) {
                Some(decl) => {
                    need(
                        decl.shape == Shape::PagedList,
                        "P9: its Trash read is not a PagedList",
                    );
                    need(
                        decl.sql.contains(&format!("'{}'", kind.id)),
                        "P9: its Trash read does not name it",
                    );
                    need(
                        decl.sql.contains("trashed_by IS NULL"),
                        "P9: its Trash read lists a capture alone",
                    );
                }
                None => need(false, "P9: its Trash read is not a registered read"),
            }
        }
        Trash::Purged(why) => {
            need(!trashable, "P9: it has a trash and lists none");
            need(
                !why.trim().is_empty(),
                "P9: it is purged outright and says no why",
            );
        }
    }
    // Holder.
    if let Some(holder) = kind.holder {
        need(
            !holder.holds.is_empty() && !holder.counts.is_empty(),
            "N11: a holder holds nothing or counts nothing",
        );
        for count in holder.counts {
            match read_named(count) {
                Some(decl) => need(
                    decl.shape == Shape::Aggregate,
                    "N11: a held count is not an Aggregate read",
                ),
                None => need(false, "N11: its held-count read is not registered"),
            }
        }
        for held in holder.holds {
            need(
                KINDS.iter().any(|row| row.id == *held),
                "N11: it holds a kind that is not declared",
            );
        }
    }
    // Versions, export, share.
    match kind.versions {
        Versions::Kept(format) => need(
            !format(&shown()).trim().is_empty(),
            "P1: its earlier-versions formatter says nothing",
        ),
        Versions::None(why) => need(
            !why.trim().is_empty(),
            "P1: it keeps no versions and says no why",
        ),
    }
    match kind.export {
        Export::File { header, format } => {
            need(
                header.starts_with("centraid.")
                    && header
                        .rsplit_once(".v")
                        .is_some_and(|(_, version)| version.parse::<u32>().is_ok()),
                "D12: its export header carries no format version",
            );
            need(
                !format(&shown()).trim().is_empty(),
                "P4: its export formatter says nothing",
            );
        }
        Export::Within(host) => need(
            host == "vault" || ids().contains(host),
            "P4: it exports inside a kind that is not declared",
        ),
    }
    match kind.share {
        Share::Payload(format) => need(
            !format(&shown()).trim().is_empty(),
            "P4: its share formatter says nothing",
        ),
        Share::Never(why) => need(
            !why.trim().is_empty(),
            "P4: it is never shared and says no why",
        ),
    }
    if kind.id == "locker_item" {
        need(
            matches!(kind.share, Share::Never(_)),
            "P4: a Locker item cannot be shared",
        );
    }
    // Home shape, held to `home_shape` and `entity_kind`.
    let sits: BTreeSet<String> = kind
        .home
        .sits_in
        .iter()
        .map(|home| (*home).to_owned())
        .collect();
    need(
        sits == facts.homes.get(kind.id).cloned().unwrap_or_default(),
        "P8: where it may sit is not what home_shape says",
    );
    need(
        Some(&kind.home.top) == facts.top.get(kind.id),
        "P8: whether it may stand at the top is not what entity_kind says",
    );
    need(
        kind.home.capture == facts.captured.contains(kind.id),
        "S12: whether a capture may be homed in it is not what home_shape says",
    );
    // Footers, held to the vault's own tables.
    let has = |footer: Footer| kind.footers.contains(&footer);
    need(
        has(Footer::Attachments) == kind.home.capture,
        "P8: Attachments are the kinds that take a capture",
    );
    need(
        has(Footer::Linked) == facts.linkable.contains(kind.id),
        "P8: Linked are the linkable kinds",
    );
    need(
        has(Footer::MentionedIn) == facts.linkable.contains(kind.id),
        "P8: MentionedIn are the linkable kinds",
    );
    need(
        has(Footer::Says) == facts.sourced.contains(kind.id),
        "P3: Says are the followed kinds",
    );
    need(
        has(Footer::Origin) == (facts.sourced.contains(kind.id) || facts.arrives.contains(kind.id)),
        "P8: Origin are the kinds that arrive from outside",
    );
    found
}

#[test]
fn every_kind_keeps_every_promise_its_row_declares() {
    let world = World::new("registry-kinds");
    let facts = facts(&world);
    let declared: Vec<&str> = KINDS.iter().map(|kind| kind.id).collect();
    let vault: Vec<&str> = KIND_SPECS.iter().map(|spec| spec.name).collect();
    assert_eq!(declared.len(), ids().len(), "a kind is declared twice");
    assert_eq!(
        ids(),
        vault.iter().copied().collect::<BTreeSet<_>>(),
        "one row per vault entity kind"
    );
    let problems: Vec<String> = KINDS
        .iter()
        .flat_map(|kind| kind_problems(kind, &facts))
        .collect();
    assert!(problems.is_empty(), "{problems:#?}");
    // Holders are the vault's: what is a home, an account (its lines) and a person (its touches).
    let holders: BTreeSet<&str> = KINDS
        .iter()
        .filter(|kind| kind.holder.is_some())
        .map(|kind| kind.id)
        .collect();
    let mut expected: BTreeSet<&str> = facts
        .homes
        .values()
        .flatten()
        .map(String::as_str)
        .filter(|home| !matches!(*home, "tag" | "category" | "workout_kind" | "touch_kind"))
        .collect();
    expected.extend(facts.captured.iter().map(String::as_str));
    expected.extend(["account", "person"]);
    assert_eq!(holders, expected, "a delete names what it takes with it");
    for kind in KINDS {
        for home in kind.home.sits_in {
            if let Some(holder) = KINDS
                .iter()
                .find(|row| row.id == *home)
                .and_then(|row| row.holder)
            {
                assert!(
                    holder.holds.contains(&kind.id),
                    "{home} holds {} and does not say so",
                    kind.id
                );
            }
        }
    }
}

#[test]
fn a_kind_missing_a_promise_fails_the_registry() {
    let world = World::new("registry-kinds-red");
    let facts = facts(&world);
    let note = *KINDS.iter().find(|kind| kind.id == "note").expect("a note");
    assert!(kind_problems(&note, &facts).is_empty());
    let nameless = KindDecl { noun: "", ..note };
    assert!(
        kind_problems(&nameless, &facts)
            .iter()
            .any(|text| text.contains("P9: no noun"))
    );
    let lost = KindDecl {
        trash: Trash::Listed("notes.nowhere"),
        ..note
    };
    assert!(
        kind_problems(&lost, &facts)
            .iter()
            .any(|text| text.contains("Trash read"))
    );
    let unsure = KindDecl {
        holder: None,
        footers: &[],
        ..note
    };
    assert!(
        !kind_problems(&unsure, &facts).is_empty(),
        "its footers are the vault's"
    );
    let silent = KindDecl {
        export: Export::Within("nowhere"),
        ..note
    };
    assert!(
        kind_problems(&silent, &facts)
            .iter()
            .any(|text| text.contains("exports inside"))
    );
    let item = *KINDS
        .iter()
        .find(|kind| kind.id == "locker_item")
        .expect("an item");
    let shared = KindDecl {
        share: Share::Payload(centraid_domain::kind::plain),
        ..item
    };
    assert!(
        kind_problems(&shared, &facts)
            .iter()
            .any(|text| text.contains("cannot be shared"))
    );
    let held = KindDecl {
        home: centraid_domain::kind::Home {
            top: false,
            ..note.home
        },
        ..note
    };
    assert!(
        kind_problems(&held, &facts)
            .iter()
            .any(|text| text.contains("stand at the top"))
    );
}

#[test]
fn a_formatter_makes_finished_plain_text() {
    let note = KINDS.iter().find(|kind| kind.id == "note").expect("a note");
    let Share::Payload(share) = note.share else {
        panic!("a note is shared");
    };
    assert_eq!(share(&shown()), "Dal\n\nSoak the lentils.");
    let Versions::Kept(earlier) = note.versions else {
        panic!("a note keeps versions");
    };
    assert_eq!(earlier(&shown()), "Earlier versions of this note");
}

// ---------------------------------------------------------------------------------------------
// Actions
// ---------------------------------------------------------------------------------------------

fn verb_of(command: &str) -> &str {
    command.split_once('.').map_or(command, |(_, verb)| verb)
}

fn schemas(world: &World) -> BTreeMap<String, Value> {
    world
        .registry
        .names()
        .into_iter()
        .map(|name| {
            let schema = world
                .registry
                .get(name)
                .expect("a command")
                .schema()
                .clone();
            (name.to_owned(), schema)
        })
        .collect()
}

#[test]
fn the_action_verbs_and_the_system_verbs_are_the_vaults_verbs() {
    let world = World::new("registry-verbs");
    let vault: BTreeSet<&str> = world.registry.names().into_iter().map(verb_of).collect();
    let actions: BTreeSet<&str> = ACTION_VERBS.into_iter().collect();
    let system: BTreeSet<&str> = SYSTEM_VERBS.into_iter().collect();
    assert_eq!(actions.len(), 102);
    assert_eq!(system.len(), 24);
    assert!(
        actions.is_disjoint(&system),
        "a verb is an action's or a system's, never both"
    );
    let both: BTreeSet<&str> = actions.union(&system).copied().collect();
    assert_eq!(
        both, vault,
        "a new vault verb is classified: an action verb, or a system verb"
    );
}

#[test]
fn every_command_with_an_action_verb_is_an_action_and_no_system_command_is() {
    let world = World::new("registry-commands");
    let commands: BTreeSet<&str> = world.registry.names().into_iter().collect();
    let verbs: BTreeSet<&str> = ACTION_VERBS.into_iter().collect();
    let wanted: BTreeSet<&str> = commands
        .iter()
        .copied()
        .filter(|command| verbs.contains(verb_of(command)) && !SYSTEM_COMMANDS.contains(command))
        .collect();
    let wrapped: BTreeSet<&str> = ACTIONS.iter().map(|action| action.command).collect();
    assert_eq!(wanted.len(), 174);
    assert_eq!(wrapped, wanted);
    for action in ACTIONS {
        assert_eq!(
            format!("{}.{}", action.kind, action.verb),
            action.command,
            "an action's name is the command's"
        );
    }
    let mut names = BTreeSet::new();
    for action in ACTIONS {
        assert!(
            names.insert(action.name()),
            "{} is declared twice",
            action.name()
        );
    }
}

fn ty_of(schema: &Value, _required: bool) -> Ty {
    let nullable = schema
        .get("type")
        .and_then(Value::as_array)
        .is_some_and(|kinds| kinds.iter().any(|kind| kind == "null"));
    if let Some(word) = schema.get("const").and_then(Value::as_str) {
        let word: &'static str = &*Box::leak(word.to_owned().into_boxed_str());
        return Ty::OneOf(Box::leak(vec![word].into_boxed_slice()));
    }
    if let Some(words) = schema.get("enum").and_then(Value::as_array) {
        let words: Vec<&str> = words.iter().filter_map(Value::as_str).collect();
        let words: &'static [&'static str] = Box::leak(
            words
                .into_iter()
                .map(|word| &*Box::leak(word.to_owned().into_boxed_str()))
                .collect::<Vec<&'static str>>()
                .into_boxed_slice(),
        );
        return if nullable {
            Ty::NullableOneOf(words)
        } else {
            Ty::OneOf(words)
        };
    }
    // `Ty` carries explicit nullability independently of field requiredness.
    let kind = match schema.get("type") {
        Some(Value::String(kind)) => kind.clone(),
        Some(Value::Array(kinds)) => kinds
            .iter()
            .filter_map(Value::as_str)
            .find(|kind| *kind != "null")
            .unwrap_or("string")
            .to_owned(),
        _ => panic!("untyped field {schema}"),
    };
    match kind.as_str() {
        "string" if nullable => Ty::NullableText,
        "string" => Ty::Text,
        "integer" => Ty::Int,
        "number" => Ty::Num,
        "boolean" => Ty::Bool,
        "array" => Ty::List,
        "object" => Ty::Object,
        other => panic!("unknown type {other}"),
    }
}

fn action_input(schema: &Value, action: &ActionDecl) -> Value {
    let Some(variants) = schema["oneOf"].as_array() else {
        return schema.clone();
    };
    let variants_by_name: BTreeSet<_> = variants
        .iter()
        .map(|v| v["title"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(variants_by_name.len(), variants.len());
    assert_eq!(
        variants_by_name,
        ACTIONS
            .iter()
            .filter(|a| a.command == action.command)
            .map(ActionDecl::name)
            .collect::<BTreeSet<_>>()
    );
    let variant = variants
        .iter()
        .find(|v| v["title"] == action.name())
        .unwrap();
    let mut input = schema.clone();
    let names = variant["propertyNames"]["enum"].as_array().unwrap();
    let properties = input["properties"].as_object_mut().unwrap();
    properties.retain(|k, _| names.iter().any(|n| n == k));
    assert_eq!(names.len(), properties.len());
    if let Some(restrictions) = variant["properties"].as_object() {
        for (name, extra) in restrictions {
            properties
                .get_mut(name)
                .unwrap()
                .as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
        }
    }
    if let Some(required) = variant["required"].as_array() {
        input["required"]
            .as_array_mut()
            .unwrap()
            .extend_from_slice(required);
    }
    input
}

#[test]
fn pdf_actions_require_docs_and_never_offer_chat_the_document_payload() {
    let world = World::new("pdf-catalogue");
    let text: BTreeSet<_> = chat::write_fields("document.add")
        .iter()
        .map(|f| f.name)
        .collect();
    assert_eq!(
        text,
        BTreeSet::from(["title", "body_text", "media_type", "parent_id"])
    );
    for name in ["document.add/file", "document.add/pdf"] {
        assert!(chat::write_fields(name).is_empty());
    }
    let schemas = schemas(&world);
    for (command, private) in [
        ("document.edit_pdf", "changes"),
        ("document.add/pdf", "sources"),
        ("document.set_signature", "sealed"),
    ] {
        let action = ACTIONS
            .iter()
            .find(|entry| entry.name() == command)
            .unwrap();
        assert_eq!(action.handoff(), Some(Handoff::Open));
        assert!(action.says().is_none());
        let schema = action_input(&schemas[action.command], action);
        let properties = schema["properties"].as_object().unwrap();
        let required = schema["required"].as_array().unwrap();
        assert_eq!(properties.len(), action.input.len());
        assert!(required.iter().any(|key| key == private));
        for field in action.input {
            assert_eq!(field.required, required.iter().any(|key| key == field.name));
            assert_eq!(field.ty, ty_of(&properties[field.name], field.required));
        }
    }
}

#[test]
fn commands_keep_identity_and_content_fields_distinct() {
    for action in ACTIONS {
        let has = |name: &str| action.input.iter().any(|f| f.name == name);
        let standard = matches!(action.verb, "add" | "edit" | "log" | "save");
        assert!(
            !(standard && has("name")),
            "{}: record names use title",
            action.name()
        );
        assert!(!has("item_id"), "{}: the target uses id", action.name());
        if has("splits")
            || (action.verb == "split"
                && ACTIONS.iter().any(|peer| {
                    peer.kind == action.kind && peer.input.iter().any(|f| f.name == "splits")
                }))
        {
            assert!(
                has("splits") && !has("parts"),
                "{}: use splits consistently",
                action.name()
            );
        }
        let text = match action.name().as_str() {
            "document.add/file" | "document.replace" => "extracted_text",
            "document.add" | "document.edit" => "body_text",
            "person.add_note" => "body",
            _ => continue,
        };
        for key in ["text", "body", "body_text", "extracted_text"] {
            assert_eq!(
                has(key),
                key == text,
                "{}: expected {text} only",
                action.name()
            );
        }
    }
}

#[test]
fn only_the_screen_can_write_exercises_and_water() {
    for command in ["workout.add", "workout.edit"] {
        let workout = ACTIONS.iter().find(|a| a.command == command).unwrap();
        assert!(
            workout
                .input
                .iter()
                .any(|field| field.name == "exercises" && field.screen)
        );
        assert!(chat::write_field(command, "exercises").is_none());
        assert!(chat::write_field(command, "people").is_some());
    }
    for command in ["water.add", "water.remove", "water.restore"] {
        let water = ACTIONS.iter().find(|a| a.command == command).unwrap();
        assert_eq!(water.handoff(), Some(Handoff::Open));
        assert!(chat::write_fields(command).is_empty());
    }
    for command in ["container.add", "container.edit", "entity.move"] {
        let action = ACTIONS.iter().find(|a| a.command == command).unwrap();
        assert!(action.input.iter().any(|f| f.name == "parent_id"));
        assert!(!action.input.iter().any(|f| f.name == "parent"));
    }
}

#[test]
fn every_actions_input_is_its_commands_own_input_type() {
    let world = World::new("registry-inputs");
    let schemas = schemas(&world);
    let mut type_mismatches = Vec::new();
    for action in ACTIONS {
        let schema = action_input(&schemas[action.command], action);
        let properties = schema["properties"]
            .as_object()
            .cloned()
            .unwrap_or_default();
        let required: BTreeSet<&str> = schema["required"]
            .as_array()
            .map(|names| names.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        let declared: BTreeSet<&str> = action.input.iter().map(|field| field.name).collect();
        assert_eq!(
            declared.len(),
            action.input.len(),
            "{} repeats a field",
            action.name()
        );
        if let Some(pins) = properties.get("mentions") {
            assert!(!required.contains("mentions"), "{}", action.name());
            assert_eq!(pins["type"], "array");
            assert_eq!(
                pins["maxItems"],
                centraid_vault::commands::mention::MAX_PINS
            );
            assert_eq!(pins["items"]["required"], json!(["title", "id"]));
            assert_eq!(pins["items"]["additionalProperties"], false);
        }
        if action.verb == "edit"
            && let Some(expected) = properties
                .get("expected_current")
                .and_then(|guard| guard["properties"].as_object())
        {
            for key in expected.keys() {
                assert!(
                    declared.contains(key.as_str()),
                    "{}: the stale-write guard uses a different key for {key}",
                    action.name()
                );
            }
        }
        assert_eq!(
            declared,
            properties
                .keys()
                .map(String::as_str)
                .filter(|name| *name != "mentions")
                .collect::<BTreeSet<_>>(),
            "{}: its input has the command's fields",
            action.name()
        );
        for field in action.input {
            let actual = ty_of(&properties[field.name], required.contains(field.name));
            if field.ty != actual {
                type_mismatches.push(format!(
                    "{}.{}: catalogue {:?}, schema {:?}",
                    action.name(),
                    field.name,
                    field.ty,
                    actual
                ));
            }
            if field.minted {
                assert!(
                    matches!(field.name, "id" | "new_item_id"),
                    "{}.{}: only an id is minted",
                    action.name(),
                    field.name
                );
            } else {
                assert_eq!(
                    field.required,
                    required.contains(field.name),
                    "{}.{}",
                    action.name(),
                    field.name
                );
            }
        }
        if action.target == Target::Set {
            assert!(
                action.input.iter().any(|field| field.name == "ids"),
                "{}: a set action takes ids",
                action.name()
            );
        }
    }
    assert!(
        type_mismatches.is_empty(),
        "action input type mismatches:\n{}",
        type_mismatches.join("\n")
    );
    assert_eq!(MAX_TARGETS, 500);
}

#[test]
fn write_arguments_match_the_command_types_item_shapes_and_limits() {
    use centraid_domain::action::{ChatInput, SemanticType, reference};
    use centraid_vault::commands::{money::FLOWS, txn::CATEGORIZE_MAX};

    let schemas = schemas(&World::new("write-collections"));
    assert_eq!(CATEGORIZE_MAX, 2_000);
    for action in chat::writes() {
        let op = action.op.as_str();
        let schema = action_input(&schemas[action.decl.command], action.decl);
        let props = &schema["properties"];
        if action.decl.target == Target::Set {
            let ids = &props["ids"];
            let limit = if op == "transaction.categorize" {
                assert_eq!(props["expected_unfiled"]["maxProperties"], CATEGORIZE_MAX);
                assert_eq!(
                    chat::write_field(op, "ids").unwrap().ty,
                    SemanticType::SetRef
                );
                CATEGORIZE_MAX
            } else {
                assert!(
                    action
                        .decl
                        .input
                        .iter()
                        .any(|f| f.name == "ids" && f.chat == Some(ChatInput::Selection)),
                    "{op}"
                );
                assert!(chat::write_field(op, "id").unwrap().required, "{op}");
                MAX_TARGETS
            };
            assert_eq!(ids["minItems"], 1, "{op}");
            assert_eq!(ids["maxItems"], limit, "{op}");
            assert_eq!(ids["items"]["type"], "string", "{op}");
        }
        for field in &action.fields {
            let key = field.name;
            let prop = &props[key];
            let item = &prop["items"];
            match (ty_of(prop, field.required), field.ty) {
                (Ty::List, SemanticType::TextList(max)) => {
                    assert_eq!(max, 512);
                    assert_eq!(key, "items");
                    assert_eq!(prop["minItems"], 1);
                    assert_eq!(prop["maxItems"], max);
                    assert_eq!(item["type"], "string");
                    assert_eq!(item["minLength"], 1);
                }
                (Ty::List, SemanticType::RefList(max)) => {
                    assert_eq!(reference(op, key).unwrap().targets, ["person"]);
                    if key == "guests" {
                        assert_eq!(max, 100);
                        assert!(prop.get("maxItems").is_none());
                        assert_eq!(item["type"], "object");
                        assert_eq!(item["properties"]["person_id"]["type"], "string");
                        assert!(item.get("required").is_none());
                    } else {
                        assert_eq!(key, "people");
                        assert_eq!(
                            max,
                            if action.decl.kind == "workout" {
                                50
                            } else {
                                100
                            }
                        );
                        assert_eq!(prop["maxItems"], max, "{op}");
                        assert_eq!(
                            prop["minItems"].as_u64().unwrap_or_default(),
                            u64::from(op == "touch.add")
                        );
                        assert_eq!(item["type"], "string");
                        assert_eq!(item["minLength"], 1);
                    }
                }
                (Ty::List, SemanticType::Splits(max)) => {
                    assert_eq!(max, 50);
                    assert_eq!((op, key), ("transaction.split", "splits"));
                    assert_eq!(prop["maxItems"], max);
                    assert_eq!(item["type"], "object");
                    assert_eq!(item["additionalProperties"], false);
                    assert_eq!(item["required"], json!(["category_id", "amount", "flow"]));
                    let part = &item["properties"];
                    assert_eq!(part.as_object().unwrap().len(), 4);
                    assert_eq!(part["flow"]["enum"], json!(FLOWS));
                    assert_eq!(part["amount"]["type"], "string");
                    assert_eq!(part["category_id"]["type"], "string");
                    assert_eq!(ty_of(&part["memo"], false), Ty::NullableText);
                }
                (Ty::List, SemanticType::SetRef) => {
                    assert_eq!((op, key), ("transaction.categorize", "ids"))
                }
                (Ty::OneOf(words) | Ty::NullableOneOf(words), SemanticType::Enum(values)) => {
                    assert_eq!(values, words, "{op}.{key}")
                }
                (
                    Ty::Text | Ty::NullableText,
                    SemanticType::Text
                    | SemanticType::Date
                    | SemanticType::DateTime
                    | SemanticType::Money
                    | SemanticType::Phone
                    | SemanticType::Email
                    | SemanticType::ContactValue
                    | SemanticType::EntityRef
                    | SemanticType::Enum(_),
                )
                | (Ty::Int | Ty::Num, SemanticType::Number)
                | (Ty::Bool, SemanticType::Bool) => {}
                (wire, semantic) => panic!("{op}.{key}: cannot send {semantic:?} as {wire:?}"),
            }
        }
    }
}

#[test]
fn each_flag_is_fixed_by_its_qualifier_and_undo_uses_the_same_flag() {
    use centraid_vault::commands::flag::Flag;

    for (verb, inverse) in [("set", "clear"), ("clear", "set")] {
        let base = format!("flag.{verb}");
        assert!(!chat::writes().iter().any(|action| action.op == base));
        for flag in Flag::ALL {
            let value = flag.as_str();
            let op = format!("{base}/{value}");
            let action = chat::writes().iter().find(|a| a.op == op).unwrap();
            assert_eq!(action.decl.command, base);
            assert_eq!(action.decl.qualifier, Some(value));
            assert_eq!(action.decl.confirm, Confirm::None);
            let [("flag", fixed)] = action.decl.chat_fixed else {
                panic!("{op}")
            };
            assert_eq!(serde_json::from_str::<String>(fixed).unwrap(), value);
            assert_eq!(action.fields.len(), 1);
            assert_eq!(action.fields[0].name, "id");
            assert!(action.fields[0].required);
            assert_eq!(inverse_of(&op).name(), format!("flag.{inverse}/{value}"));
            let say = action.decl.says().unwrap();
            let (word, kinds): (_, &[&str]) = match flag {
                Flag::Starred => (
                    "star",
                    &["document", "locker_item", "note", "person", "photo", "task"],
                ),
                Flag::Archived => ("archive", &["locker_item", "account", "category", "photo"]),
            };
            assert_eq!(say.kinds, kinds);
            let prefix = if verb == "set" { "" } else { "un" };
            assert_eq!(say.verb, format!("{prefix}{word}"));
        }
    }
}

/// Everything wrong with one action, as sentences.
fn action_problems(action: &ActionDecl, all: &[ActionDecl]) -> Vec<String> {
    let mut found = Vec::new();
    let mut need = |holds: bool, what: &str| {
        if !holds {
            found.push(format!("{}: {what}", action.name()));
        }
    };
    match action.inverse {
        Inverse::Pair(name) => need(
            all.iter().any(|row| row.name() == name),
            "its inverse is not an action",
        ),
        Inverse::Restore => {}
        Inverse::None => need(
            action.confirm != Confirm::None,
            "it has no inverse and no outlined or owner class",
        ),
    }
    match action.chat {
        Chat::Direct(say) | Chat::Card(_, say) => {
            need(!say.verb.is_empty(), "it says an empty verb");
            need(
                !say.kinds.is_empty(),
                "it is Direct and says nothing on any kind: screen-only",
            );
            for kind in say.kinds {
                need(
                    chat::KINDS
                        .iter()
                        .any(|row| row.id == *kind && row.writable),
                    "it says a kind the model has no word for",
                );
            }
        }
        Chat::Handoff(_) => {}
    }
    for with in action.with {
        need(
            all.iter().any(|row| row.command == *with),
            "it runs a command that is not an action",
        );
    }
    found
}

#[test]
fn every_action_has_an_inverse_or_asks_first_and_chat_reaches_it() {
    let problems: Vec<String> = ACTIONS
        .iter()
        .flat_map(|action| action_problems(action, ACTIONS))
        .collect();
    assert!(problems.is_empty(), "{problems:#?}");
}

#[test]
fn an_action_with_no_inverse_and_no_class_or_that_is_screen_only_fails() {
    let trash = ACTIONS
        .iter()
        .find(|a| a.command == "entity.trash")
        .expect("trash");
    assert!(action_problems(trash, ACTIONS).is_empty());
    let bare = ActionDecl {
        inverse: Inverse::None,
        ..*trash
    };
    assert!(
        action_problems(&bare, ACTIONS)
            .iter()
            .any(|text| text.contains("no inverse"))
    );
    let asking = ActionDecl {
        inverse: Inverse::None,
        confirm: Confirm::Outlined,
        ..*trash
    };
    assert!(action_problems(&asking, ACTIONS).is_empty());
    let lost = ActionDecl {
        inverse: Inverse::Pair("entity.nowhere"),
        ..*trash
    };
    assert!(
        action_problems(&lost, ACTIONS)
            .iter()
            .any(|text| text.contains("not an action"))
    );
    let screen_only = ActionDecl {
        chat: Chat::Direct(centraid_domain::action::Say {
            verb: "delete",
            kinds: &[],
            qualifier: None,
            fixed: &[],
            filled: &[],
        }),
        ..*trash
    };
    assert!(
        action_problems(&screen_only, ACTIONS)
            .iter()
            .any(|text| text.contains("screen-only"))
    );
    let unsaid = ActionDecl {
        chat: Chat::Direct(centraid_domain::action::Say {
            verb: "",
            kinds: &["note"],
            qualifier: None,
            fixed: &[],
            filled: &[],
        }),
        ..*trash
    };
    assert!(
        action_problems(&unsaid, ACTIONS)
            .iter()
            .any(|text| text.contains("empty verb"))
    );
}

#[test]
fn chat_input_metadata_is_preserved_when_builder_methods_precede_say() {
    const FIXED: &[(&str, &str)] = &[("rel", "\"contains\"")];
    const FILLED: &[(&str, &str)] = &[("parent_id", "current folder")];
    let before_say = act(
        centraid_domain::action::Planner::Write,
        "note",
        "add",
        "note.add",
        &[],
    )
    .fixed(FIXED)
    .filled(FILLED)
    .say("create", &["note"]);
    let after_say = act(
        centraid_domain::action::Planner::Write,
        "note",
        "add",
        "note.add",
        &[],
    )
    .say("create", &["note"])
    .fixed(FIXED)
    .filled(FILLED);

    for action in [&before_say, &after_say] {
        let say = action.says().expect("direct chat action");
        assert_eq!(say.fixed, FIXED);
        assert_eq!(say.filled, FILLED);
    }
}

#[test]
fn what_chat_says_names_one_action_and_each_action_one_verb() {
    let mut said: BTreeMap<(&str, &str, Option<&str>), String> = BTreeMap::new();
    for action in ACTIONS {
        if let Some(say) = action.says() {
            for kind in say.kinds {
                if let Some(other) = said.insert((say.verb, kind, say.qualifier), action.name()) {
                    panic!(
                        "`{} {kind}` is said by {other} and {}",
                        say.verb,
                        action.name()
                    );
                }
            }
        }
    }
}

#[test]
fn transaction_edit_exposes_only_its_editable_fields_to_chat() {
    let action = ACTIONS
        .iter()
        .find(|action| action.name() == "transaction.edit")
        .expect("transaction edit is registered");
    let fields = chat::write_fields(action.command);
    let names: BTreeSet<_> = fields.iter().map(|f| f.name).collect();
    for field in [
        "amount",
        "flow",
        "account_id",
        "posted_on",
        "title",
        "status",
    ] {
        assert!(action.input.iter().any(|f| f.name == field));
    }
    for field in ["id", "amount", "flow", "account_id", "posted_on", "title"] {
        assert!(names.contains(field), "missing {field}");
    }
    for field in [
        "amount_minor",
        "account",
        "date",
        "name",
        "original_amount",
        "original_amount_minor",
        "original_currency",
        "splits",
    ] {
        assert!(!names.contains(field), "unexpected {field}");
    }
}

#[test]
fn the_confirm_classes_and_the_chat_surfaces_are_the_catalogues_rules() {
    let named = |wanted: &[&str]| -> BTreeSet<String> {
        wanted.iter().map(|name| (*name).to_owned()).collect()
    };
    let by = |keep: &dyn Fn(&ActionDecl) -> bool| -> BTreeSet<String> {
        ACTIONS
            .iter()
            .filter(|action| keep(action))
            .map(ActionDecl::name)
            .collect()
    };
    let handoff = |reason: Handoff| by(&|action| action.handoff() == Some(reason));
    assert_eq!(
        handoff(Handoff::PickFile),
        named(&[
            "document.add/file",
            "document.replace",
            "photo.add",
            "locker.import",
            "note.import",
            "person.import_vcf",
            "person.import_csv",
            "transaction.import",
            "event.add/ics",
            "event.import_ics",
            "health.import",
            "health.import_apple_xml",
        ])
    );
    assert_eq!(handoff(Handoff::Reveal), named(&["locker.totp_code"]));
    assert_eq!(
        handoff(Handoff::OwnerCheck),
        named(&[
            "transaction.export_csv",
            "transaction.export_json",
            "vault.export_all",
            "event.export_ics",
            "task.export_ics",
            "note.export",
            "document.export_zip",
            "photo.export_zip",
            "person.export_vcf",
            "person.export_csv",
            "health.export_csv",
            "locker.export",
        ])
    );
    assert_eq!(
        handoff(Handoff::Destructive),
        named(&[
            "entity.purge",
            "entity.empty_trash",
            "concept.merge",
            "category.delete",
            "person.merge",
            "place.merge",
            "account.edit/currency",
        ])
    );
    // Every export asks the OS owner check, and every purge, merge and currency change asks first.
    for action in ACTIONS {
        let verb = action.verb;
        if verb.starts_with("export") {
            assert_eq!(action.confirm, Confirm::Owner, "{}", action.name());
            assert_eq!(action.inverse, Inverse::None, "{}", action.name());
        }
        if matches!(verb, "purge" | "empty_trash" | "merge") {
            assert_eq!(action.confirm, Confirm::Outlined, "{}", action.name());
            assert_eq!(action.inverse, Inverse::None, "{}", action.name());
        }
    }
    // Undo is the runtime's own: no catalogue row is `history.undo`.
    assert!(
        ACTIONS
            .iter()
            .all(|action| action.command != "history.undo")
    );
    // A set is one of the shared verbs.
    assert_eq!(
        by(&|action| action.target == Target::Set),
        named(&[
            "entity.trash",
            "entity.restore",
            "entity.move",
            "flag.set/starred",
            "flag.set/archived",
            "flag.clear/starred",
            "flag.clear/archived",
            "tag.add",
            "tag.remove",
            "transaction.categorize",
        ])
    );
}

#[test]
fn pairs_take_each_other_back() {
    let by_name: BTreeMap<String, &ActionDecl> = ACTIONS
        .iter()
        .map(|action| (action.name(), action))
        .collect();
    // A creator is taken back by trashing, or for a label purging, what the commit made, and a
    // relationship by setting what the two were before; every other pair is a pair both ways, or an
    // action that is its own inverse.
    let creators = [
        "entity.trash",
        "entity.purge",
        "edge.remove",
        "person.set_relationship",
    ];
    for action in ACTIONS {
        if let Inverse::Pair(back) = action.inverse {
            if creators.contains(&back) {
                continue;
            }
            let other = by_name[back];
            assert!(
                matches!(other.inverse, Inverse::Pair(name) if name == action.name())
                    || back == action.name(),
                "{} is taken back by {back}, which does not take it back",
                action.name()
            );
        }
    }
    let currency = by_name["account.edit/currency"];
    assert_eq!(currency.confirm, Confirm::Outlined);
    assert_eq!(currency.inverse, Inverse::Pair("account.edit/currency"));
    assert!(currency.chat_is_a_card());
}

#[test]
fn tag_catalogue_matches_the_kinds_allowed_by_the_tagged_wildcard() {
    let mut expected: Vec<&str> = centraid_domain::chat::KINDS
        .iter()
        .filter(|kind| kind.writable && Kind::parse(kind.id).is_some_and(Kind::is_link_end))
        .map(|kind| kind.id)
        .collect();
    expected.sort_unstable();
    for name in ["tag.add", "tag.remove"] {
        let action = ACTIONS
            .iter()
            .find(|action| action.name() == name)
            .expect("tag action");
        let mut actual: Vec<&str> = action
            .says()
            .expect("tag action is in the catalogue")
            .kinds
            .to_vec();
        actual.sort_unstable();
        assert_eq!(actual, expected, "{name} follows Kind::is_link_end");
    }
    let move_kinds = ACTIONS
        .iter()
        .find(|action| action.name() == "entity.move")
        .and_then(|action| action.says())
        .expect("move action")
        .kinds;
    assert!(move_kinds.contains(&"event"));
}

trait Card {
    fn chat_is_a_card(&self) -> bool;
}

impl Card for ActionDecl {
    fn chat_is_a_card(&self) -> bool {
        self.handoff() == Some(Handoff::Destructive)
    }
}

// ---------------------------------------------------------------------------------------------
// Undo, against a live vault
// ---------------------------------------------------------------------------------------------

/// Run an action's inverse by name, over the ids it was run on.
fn inverse_of(action: &str) -> &'static ActionDecl {
    let found = ACTIONS
        .iter()
        .find(|row| row.name() == action)
        .expect("an action");
    let Inverse::Pair(back) = found.inverse else {
        panic!("{action} has no paired inverse");
    };
    ACTIONS
        .iter()
        .find(|row| row.name() == back)
        .expect("its inverse")
}

#[test]
fn undo_pairs_put_a_whole_set_back_in_one_commit() {
    let world = World::new("registry-undo-set");
    let book = world.notebook("Recipes");
    let notes: Vec<String> = (0..3)
        .map(|at| world.note(&format!("Note {at}"), &book))
        .collect();
    let state = |id: &str| -> bool {
        let connection =
            Connection::open_with_flags(world.vault.path(), OpenFlags::SQLITE_OPEN_READ_ONLY)
                .expect("a file");
        connection
            .query_row(
                "SELECT deleted_at IS NOT NULL FROM entity WHERE id = ?1",
                [centraid_vault::id::parse_id_bytes(id)
                    .expect("id")
                    .as_slice()],
                |row| row.get(0),
            )
            .expect("a row")
    };
    let trash = ACTIONS
        .iter()
        .find(|row| row.name() == "entity.trash")
        .expect("trash");
    world.ok(trash.command, json!({ "ids": notes }));
    assert!(notes.iter().all(|id| state(id)));
    world.ok(inverse_of("entity.trash").command, json!({ "ids": notes }));
    assert!(notes.iter().all(|id| !state(id)));
    // A set that includes one the vault refuses writes nothing.
    let refused = world.run(
        trash.command,
        json!({ "ids": [notes[0].clone(), "nobody"] }),
    );
    assert_ne!(refused.status, centraid_vault::CommandStatus::Executed);
    assert!(!state(&notes[0]), "atomic: none was written");
}

#[test]
fn the_flag_tag_edge_and_task_pairs_run_both_ways() {
    let world = World::new("registry-undo-pairs");
    let book = world.notebook("Recipes");
    let note = world.note("Dal", &book);
    let other = world.made("person.add", json!({ "title": "Neha Rao" }));
    let connection = || {
        Connection::open_with_flags(world.vault.path(), OpenFlags::SQLITE_OPEN_READ_ONLY)
            .expect("a file")
    };
    let starred = |id: &str| -> bool {
        connection()
            .query_row(
                "SELECT starred_at IS NOT NULL FROM entity WHERE id = ?1",
                [centraid_vault::id::parse_id_bytes(id)
                    .expect("id")
                    .as_slice()],
                |row| row.get(0),
            )
            .expect("a row")
    };
    world.ok(
        "flag.set",
        json!({ "ids": [note.clone()], "flag": "starred" }),
    );
    assert!(starred(&note));
    assert_eq!(inverse_of("flag.set/starred").command, "flag.clear");
    world.ok(
        inverse_of("flag.set/starred").command,
        json!({ "ids": [note.clone()], "flag": "starred" }),
    );
    assert!(!starred(&note));
    let tagged = || -> i64 {
        connection()
            .query_row(
                "SELECT count(*) FROM edge WHERE from_id = ?1 AND rel = 'tagged'",
                [centraid_vault::id::parse_id_bytes(&note)
                    .expect("id")
                    .as_slice()],
                |row| row.get(0),
            )
            .expect("a count")
    };
    world.ok(
        "tag.add",
        json!({ "ids": [note.clone()], "label": "dinner" }),
    );
    assert_eq!(tagged(), 1);
    world.ok(
        inverse_of("tag.add").command,
        json!({ "ids": [note.clone()], "label": "dinner" }),
    );
    assert_eq!(tagged(), 0);
    let related = || -> i64 {
        connection()
            .query_row(
                "SELECT count(*) FROM edge WHERE from_id = ?1 AND to_id = ?2 AND rel = 'about'",
                [
                    centraid_vault::id::parse_id_bytes(&note)
                        .expect("id")
                        .as_slice(),
                    centraid_vault::id::parse_id_bytes(&other)
                        .expect("id")
                        .as_slice(),
                ],
                |row| row.get(0),
            )
            .expect("a count")
    };
    let edge = json!({ "from": note, "to": other, "rel": "about" });
    world.ok("edge.add", edge.clone());
    assert_eq!(related(), 1);
    world.ok(inverse_of("edge.add").command, edge);
    assert_eq!(related(), 0);
    let task = world.made("task.add", json!({ "title": "Buy lentils" }));
    let done = || -> bool {
        connection()
            .query_row(
                "SELECT status = 'done' FROM task WHERE id = ?1",
                [centraid_vault::id::parse_id_bytes(&task)
                    .expect("id")
                    .as_slice()],
                |row| row.get(0),
            )
            .expect("a row")
    };
    world.ok("task.complete", json!({ "id": task }));
    assert!(done());
    world.ok(inverse_of("task.complete").command, json!({ "id": task }));
    assert!(!done());
}

#[test]
fn a_currency_change_is_its_own_inverse_and_an_earlier_version_rescales_too() {
    let world = World::new("registry-currency");
    let account = world.made(
        "account.add",
        json!({ "title": "Everyday", "type": "checking", "currency": "USD", "opening": "123.00", "opening_on": "2026-01-01" }),
    );
    world.made(
        "transaction.add",
        json!({ "account_id": account, "posted_on": "2026-01-02", "amount": "12.00", "flow": "out", "title": "Tea" }),
    );
    let figure = || -> (String, i64, i64) {
        let connection =
            Connection::open_with_flags(world.vault.path(), OpenFlags::SQLITE_OPEN_READ_ONLY)
                .expect("a file");
        connection
            .query_row(
                "SELECT a.currency, a.opening_minor, t.amount_minor
                   FROM account a JOIN txn t ON t.account_id = a.id WHERE a.id = ?1",
                [centraid_vault::id::parse_id_bytes(&account)
                    .expect("id")
                    .as_slice()],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .expect("a row")
    };
    assert_eq!(figure(), ("USD".to_owned(), 12_300, -1_200));
    let change = ACTIONS
        .iter()
        .find(|row| row.name() == "account.edit/currency")
        .expect("the currency change");
    world.ok(change.command, json!({ "id": account, "currency": "JPY" }));
    assert_eq!(
        figure(),
        ("JPY".to_owned(), 123, -12),
        "every figure kept in the account is rescaled"
    );
    // Undo: the inverse account.edit, carrying the old currency.
    let back = inverse_of("account.edit/currency");
    assert_eq!(back.command, "account.edit");
    let revision = |end: &str| {
        let connection =
            Connection::open_with_flags(world.vault.path(), OpenFlags::SQLITE_OPEN_READ_ONLY)
                .expect("a file");
        connection
            .query_row(
                &format!("SELECT {end}(seq) FROM revision WHERE entity_id = ?1"),
                [centraid_vault::id::parse_id_bytes(&account)
                    .expect("id")
                    .as_slice()],
                |row| row.get::<_, i64>(0),
            )
            .expect("a revision")
    };
    world.ok(back.command, json!({ "id": account, "currency": "USD" }));
    let in_yen = revision("max");
    assert_eq!(figure(), ("USD".to_owned(), 12_300, -1_200));
    world.ok(change.command, json!({ "id": account, "currency": "JPY" }));
    assert_eq!(figure().0, "JPY");
    let restore = ACTIONS
        .iter()
        .find(|row| row.name() == "history.restore_version")
        .expect("a restore");
    world.ok(
        restore.command,
        json!({ "id": account, "seq": revision("min") }),
    );
    assert_eq!(
        figure(),
        ("USD".to_owned(), 12_300, -1_200),
        "never a bare column write"
    );
    // A relabel that would lose a fraction is refused, and writes nothing.
    world.ok(
        "account.edit",
        json!({ "id": account, "opening": "123.45", "opening_on": "2026-01-01" }),
    );
    let refused = world.run(change.command, json!({ "id": account, "currency": "JPY" }));
    assert_ne!(refused.status, centraid_vault::CommandStatus::Executed);
    assert_eq!(figure(), ("USD".to_owned(), 12_345, -1_200));
    let refused = world.run(restore.command, json!({ "id": account, "seq": in_yen }));
    assert_ne!(refused.status, centraid_vault::CommandStatus::Executed);
    assert_eq!(figure(), ("USD".to_owned(), 12_345, -1_200));
}
