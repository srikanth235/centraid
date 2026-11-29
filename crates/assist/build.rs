//! THE CHAT CATALOG, generated from the domain declarations.
//!
//! `centraid-domain` declares the model-facing kinds (`KINDS`) and the actions chat
//! runs on its own (`ACTIONS`); `contracts/assist/verbs.json` is the verb
//! vocabulary (its argument line, its past tense). This writes
//! `$OUT_DIR/catalog.rs` (included by `native/meta.rs`):
//!
//! * `Kind` and `Kind::ALL`: the declared kinds, in order. An empty catalogue leaves one
//!   variant, `Undeclared`, that nothing makes, so `Kind` is still inhabited.
//! * `Verb`: the verb vocabulary of `contracts/assist/verbs.json`; a verb is live (a `VERBS`
//!   row) when a direct action of a writable kind serves it, or the runtime owns it
//!   (`builtin`: `undo`).
//! * `ACTIONS`: one lookup, `(verb, kind, qualifier)`, to the action chat runs.
//! * `KINDS` and `VERBS`: the rows of the live kinds and verbs.
//!
//! A catalogue that contradicts itself fails the build with the sentence that names
//! the declaration.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use centraid_domain::action::{ActionDecl, Field, Inverse};
use centraid_domain::chat::{ChatField, ChatKind, Source};
use serde_json::Value;

fn camel(snake: &str) -> String {
    snake
        .split('_')
        .map(|word| {
            let mut chars = word.chars();
            chars
                .next()
                .map(|first| first.to_uppercase().collect::<String>() + chars.as_str())
                .unwrap_or_default()
        })
        .collect()
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key]
        .as_str()
        .unwrap_or_else(|| panic!("catalog: `{key}` is not a string in {value}"))
}

fn at((table, column): Source) -> String {
    format!("at({table:?}, {column:?})")
}

fn field_type(name: &str) -> &'static str {
    match name {
        "text" => "FieldType::Text",
        "number" => "FieldType::Number",
        "money" => "FieldType::Money",
        "enum" => "FieldType::Enum",
        "bool" => "FieldType::Bool",
        "date" => "FieldType::Date",
        other => panic!("catalog: unknown field type {other}"),
    }
}

fn via(name: &str) -> &'static str {
    match name {
        "attendee" => "Via::Attendee",
        "about" => "Via::About",
        "subtask" => "Via::Subtask",
        "list_column" => "Via::ListColumn",
        "entry" => "Via::Entry",
        "folder_column" => "Via::FolderColumn",
        "with" => "Via::With",
        "depicts" => "Via::Depicts",
        other => panic!("catalog: unknown link via {other}"),
    }
}

fn field_expr(field: &ChatField) -> String {
    let mut out = format!(
        "field({:?}, {}, {})",
        field.name,
        field_type(field.kind),
        at(field.source)
    );
    if let Some(unit) = field.unit {
        let _ = write!(out, ".unit({unit:?})");
    }
    if !field.values.is_empty() {
        out.push_str(".values(&[");
        for (model, vault) in field.values {
            let _ = write!(out, "({model:?}, {vault:?}), ");
        }
        out.push_str("])");
    }
    out
}

fn list(names: &[&str]) -> String {
    format!(
        "&[{}]",
        names
            .iter()
            .map(|name| format!("{name:?}"))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

/// Current exceptions keep known incomplete projections out of the generated Assist surface.
/// This list is not a complete capability matrix; a route still needs planner-specific evidence.
fn assist_route_supported(action: &ActionDecl, say: &centraid_domain::action::Say) -> bool {
    !matches!(
        (action.command, say.verb, say.qualifier),
        ("checkpoint.record", "log", None)
            | ("event.add_guest", "edit", Some("guest"))
            | ("event.split", "reschedule", Some("split"))
            | ("alert.snooze", "reschedule", Some("snooze"))
            | ("reminder.add", "edit", Some("reminder"))
            | ("reminder.remove", "edit", Some("no_reminder"))
            | ("txn.split", "edit", Some("split"))
            | ("note.restore_version", "restore", Some("version"))
            | ("document.restore_version", "restore", Some("version"))
            | ("photo.set_place", "edit", Some("place"))
            | ("locker.set_field", "edit", Some("field"))
            | ("locker.remove_field", "delete", Some("field"))
    )
}

/// Some actions are safe only for part of their declared kind set: deleting an Account would
/// cascade into Money rows, and the current Park projection refuses these structural edits.
fn assist_kind_supported(
    action: &ActionDecl,
    say: &centraid_domain::action::Say,
    kind: &str,
) -> bool {
    assist_route_supported(action, say)
        && !matches!(
            (action.command, say.verb, say.qualifier, kind),
            (
                "container.move",
                "edit",
                Some("position"),
                "folder" | "notebook" | "album" | "list"
            ) | (
                "container.style",
                "edit",
                Some("color"),
                "folder" | "notebook" | "album" | "list"
            ) | ("album.set_cover", "edit", Some("cover"), "album")
                | ("tag.color", "edit", Some("label_color"), "document")
                | ("entity.move", "edit", Some("move"), _)
                | ("entity.trash", "delete", None, "account")
                | ("entity.restore", "restore", None, "account")
        )
}

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let verbs_path = root.join("contracts/assist/verbs.json");
    println!("cargo:rerun-if-changed={}", verbs_path.display());
    println!(
        "cargo:rerun-if-changed={}",
        root.join("crates/domain/src").display()
    );
    let verbs: Value =
        serde_json::from_str(&std::fs::read_to_string(&verbs_path).expect("verbs.json"))
            .expect("verbs.json is JSON");

    let live: Vec<&ChatKind> = centraid_domain::chat::KINDS.iter().collect();
    let live_ids: Vec<&str> = live.iter().map(|kind| kind.id).collect();
    let writable: Vec<&str> = live
        .iter()
        .filter(|kind| kind.writable)
        .map(|kind| kind.id)
        .collect();

    let mut out = String::new();
    out.push_str("// @generated by crates/assist/build.rs from crates/domain; do not edit.\n\n");
    out.push_str(
        "/// The model-facing kinds the runtime reads: generated from the domain's `KINDS`.\n",
    );
    out.push_str(
        "#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]\n",
    );
    out.push_str("#[serde(rename_all = \"snake_case\")]\npub enum Kind {\n");
    if live_ids.is_empty() {
        out.push_str("    /// Never made: an empty catalogue still leaves `Kind` inhabited, so the code over it stays reachable.\n    Undeclared,\n");
    }
    for id in &live_ids {
        let _ = writeln!(out, "    {},", camel(id));
    }
    out.push_str("}\n\nimpl Kind {\n");
    let _ = writeln!(out, "    pub const ALL: [Self; {}] = [", live_ids.len());
    for id in &live_ids {
        let _ = writeln!(out, "        Self::{},", camel(id));
    }
    out.push_str("    ];\n}\n\n");

    out.push_str("pub static KINDS: &[KindSpec] = &[\n");
    for kind in &live {
        let _ = writeln!(out, "    KindSpec {{");
        let _ = writeln!(out, "        app: {:?},", kind.app);
        let _ = writeln!(
            out,
            "        search: {},",
            kind.search
                .map_or("None".to_owned(), |domain| format!("Some({domain:?})"))
        );
        let _ = writeln!(out, "        kind: Kind::{},", camel(kind.id));
        let _ = writeln!(out, "        name: {:?},", kind.name);
        let _ = writeln!(out, "        plural: {:?},", kind.plural);
        let _ = writeln!(out, "        entity: {:?},", kind.entity);
        let _ = writeln!(out, "        table: {:?},", kind.table);
        let _ = writeln!(out, "        pk: {:?},", kind.pk);
        let _ = writeln!(out, "        name_source: {},", at(kind.name_source));
        match kind.date {
            Some((label, source)) => {
                let _ = writeln!(
                    out,
                    "        date: Some(DateSpec {{ label: {label:?}, source: {} }}),",
                    at(source)
                );
            }
            None => out.push_str("        date: None,\n"),
        }
        out.push_str("        fields: &[\n");
        for field in kind.fields {
            let _ = writeln!(out, "            {},", field_expr(field));
        }
        out.push_str("        ],\n        links: &[\n");
        for link in kind.links {
            assert!(
                live_ids.contains(&link.kind),
                "catalog: {} links to {}, which is not a live kind",
                kind.id,
                link.kind
            );
            let _ = writeln!(
                out,
                "            Link {{ kind: Kind::{}, label: {:?}, via: {} }},",
                camel(link.kind),
                link.label,
                via(link.via)
            );
        }
        let _ = writeln!(
            out,
            "        ],\n        trash: {},\n        container: {},\n    }},",
            kind.trash, kind.container
        );
    }
    out.push_str("];\n\n");

    out.push_str("pub static DECLARED_KINDS: &[DeclaredKind] = &[];\n\n");

    let vocabulary = verbs["verbs"].as_array().expect("verbs");
    // One row per `(chat verb, chat kind, qualifier)`: an action says one verb on its kinds.
    let direct: Vec<(&ActionDecl, &centraid_domain::action::Say)> = centraid_domain::ACTIONS
        .iter()
        .filter_map(|action| {
            action
                .says()
                .filter(|say| assist_route_supported(action, say))
                .map(|say| (action, say))
        })
        .collect();
    let backs = |name: &str| {
        direct.iter().any(|(action, say)| {
            say.verb == name
                && say
                    .kinds
                    .iter()
                    .any(|kind| writable.contains(kind) && assist_kind_supported(action, say, kind))
        })
    };
    let live_verbs: Vec<&Value> = vocabulary
        .iter()
        .filter(|verb| verb["builtin"].as_bool().unwrap_or(false) || backs(text(verb, "name")))
        .collect();
    let live_verb_names: Vec<&str> = live_verbs.iter().map(|verb| text(verb, "name")).collect();

    out.push_str("/// Every verb of `contracts/assist/verbs.json`; `VERBS` lists the ones some action backs.\n");
    out.push_str(
        "#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]\n",
    );
    out.push_str("#[serde(rename_all = \"snake_case\")]\npub enum Verb {\n");
    for verb in vocabulary {
        let _ = writeln!(out, "    {},", camel(text(verb, "name")));
    }
    out.push_str("}\n\n");

    let kind_order = |id: &str| {
        live_ids
            .iter()
            .position(|known| *known == id)
            .unwrap_or(usize::MAX)
    };
    let id_param = |action: &ActionDecl| -> &'static str {
        ["id", "item_id"]
            .into_iter()
            .find(|name| action.input.iter().any(|field| field.name == *name))
            .unwrap_or("id")
    };
    let mut commands: BTreeMap<&str, Vec<(usize, &str, &str)>> = BTreeMap::new();
    let mut seen: Vec<(&str, &str, Option<&str>)> = Vec::new();
    for (action, say) in &direct {
        assert!(
            live_verb_names.contains(&say.verb),
            "catalog: action {} says `{}`, which verbs.json does not declare",
            action.name(),
            say.verb
        );
        for kind in say.kinds {
            if !assist_kind_supported(action, say, kind) {
                continue;
            }
            assert!(
                writable.contains(kind),
                "catalog: action {} says {kind}, which is not a writable chat kind",
                action.name()
            );
            let key = (say.verb, *kind, say.qualifier);
            assert!(
                !seen.contains(&key),
                "catalog: `{} {kind}` is said twice (second: {})",
                say.verb,
                action.name()
            );
            seen.push(key);
            if say.qualifier.is_none() {
                commands.entry(say.verb).or_default().push((
                    kind_order(kind),
                    kind,
                    action.command,
                ));
            }
        }
    }

    let by_name = |name: &str| {
        centraid_domain::ACTIONS
            .iter()
            .find(|row| row.name() == name)
            .unwrap_or_else(|| panic!("catalog: no action named {name}"))
    };
    let field_names =
        |fields: &[&Field]| -> Vec<&str> { fields.iter().map(|field| field.name).collect() };
    out.push_str("/// THE ONE LOOKUP: `(verb, kind, qualifier)` to the action chat runs.\n");
    out.push_str("pub static ACTIONS: &[ActionSpec] = &[\n");
    for (action, say) in &direct {
        let inverse = match action.inverse {
            Inverse::Pair(name) => Some(by_name(name)),
            Inverse::Restore => Some(*action),
            Inverse::None => None,
        }
        .map_or("None".to_owned(), |back| {
            format!(
                "Some(InverseSpec {{ app: \"\", action: \"\", command: {:?}, id_param: {:?} }})",
                back.command,
                id_param(back)
            )
        });
        let aliases: Vec<String> = say
            .names
            .iter()
            .map(|(property, names)| format!("({property:?}, {})", list(names)))
            .collect();
        let pairs = |items: &[(&str, &str)]| {
            items
                .iter()
                .map(|(property, value)| format!("({property:?}, {value:?})"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let all: Vec<&Field> = action.input.iter().collect();
        let required: Vec<&Field> = action.input.iter().filter(|field| field.required).collect();
        let minted: Vec<&Field> = action.input.iter().filter(|field| field.minted).collect();
        for kind in say.kinds {
            if !assist_kind_supported(action, say, kind) {
                continue;
            }
            let chat_kind = live
                .iter()
                .find(|row| row.id == *kind)
                .expect("a writable kind is live");
            let _ = writeln!(
                out,
                "    ActionSpec {{ app: {:?}, action: {:?}, command: {:?}, verb: Verb::{}, qualifier: {}, kind: Kind::{}, id_param: {:?}, inverse: {inverse}, properties: {}, required: {}, aliases: &[{}], consts: &[{}], defaults: &[{}], minted: {} }},",
                chat_kind.app,
                action.name(),
                action.command,
                camel(say.verb),
                say.qualifier
                    .map_or("None".to_owned(), |q| format!("Some({q:?})")),
                camel(kind),
                id_param(action),
                list(&field_names(&all)),
                list(&field_names(&required)),
                aliases.join(", "),
                pairs(say.fixed),
                pairs(say.filled),
                list(&field_names(&minted)),
            );
        }
    }
    out.push_str("];\n\n");

    out.push_str("pub static VERBS: &[VerbSpec] = &[\n");
    for verb in &live_verbs {
        let name = text(verb, "name");
        let mut rows = commands.remove(name).unwrap_or_default();
        let pinned: Vec<&str> = verb["kindOrder"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        rows.sort_by_key(|(order, kind, _)| {
            (
                pinned
                    .iter()
                    .position(|pin| pin == kind)
                    .unwrap_or(usize::MAX),
                *order,
            )
        });
        let _ = writeln!(out, "    VerbSpec {{");
        let _ = writeln!(out, "        verb: Verb::{},", camel(name));
        let _ = writeln!(out, "        name: {name:?},");
        let _ = writeln!(out, "        args: {:?},", text(verb, "args"));
        let _ = writeln!(out, "        done: {:?},", text(verb, "done"));
        let _ = writeln!(
            out,
            "        flag: {},",
            verb["flag"]
                .as_str()
                .map_or("None".to_owned(), |flag| format!("Some({flag:?})"))
        );
        out.push_str("        commands: &[\n");
        for (_, kind, command) in rows {
            let _ = writeln!(out, "            (Kind::{}, {command:?}),", camel(kind));
        }
        out.push_str("        ],\n    },\n");
    }
    out.push_str("];\n\n");

    out.push_str("pub static DECLARED_VERBS: &[DeclaredVerb] = &[];\n");

    let target = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR")).join("catalog.rs");
    std::fs::write(target, out).expect("write catalog.rs");
}
