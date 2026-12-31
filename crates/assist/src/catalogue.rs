use crate::manifest::{ActionCard, CatalogManifest, FieldCard, FieldType, GuideCard, ReadCard};
use centraid_domain::action::{ActionDecl, Confirm, Inverse};
use centraid_domain::chat::{
    KINDS as CHAT_KINDS, WriteAction, WriteField, enum_cues_for, kinds, writes,
};

pub(super) fn from_domain() -> CatalogManifest {
    let actions = writes().iter().map(action_card).collect();
    let reads = kinds()
        .iter()
        .filter_map(|kind| kind.table.as_ref())
        .filter(|table| table.name != "vault")
        .map(|table| {
            let fields = table
                .columns
                .iter()
                .map(|column| {
                    let field_type = FieldType::from(column.ty);
                    let cue = match &field_type {
                        FieldType::Enum(values) => {
                            format_enum_with_cues(&table.name, &column.name, values)
                        }
                        FieldType::EntityRef => match column.ty {
                            centraid_domain::chat::ColType::LinkRef(targets) => {
                                Some(targets.join("|"))
                            }
                            _ => None,
                        },
                        _ => column.unit.map(str::to_owned),
                    };
                    FieldCard {
                        name: column.name.clone(),
                        field_type,
                        required: false,
                        cue,
                    }
                })
                .collect();
            ReadCard {
                kind: table.name.clone(),
                app: table.app.to_owned(),
                gloss: format!("find or filter {}", table.name.replace('_', " ")),
                fields,
            }
        })
        .collect();
    let mut manifest = CatalogManifest {
        protocol_hash: crate::manifest::PROTOCOL_HASH.to_owned(),
        catalog_hash: String::new(),
        actions,
        reads,
        guides: default_guides(),
    };
    manifest.catalog_hash = manifest.compute_catalog_hash();
    manifest
}

fn action_field(kind: &str, field: &WriteField) -> FieldCard {
    let field_type = FieldType::from(field.ty);
    let cue = match (kind, field.name) {
        ("touch", "kind") => Some(
            enum_cues_for(kind, field.name)
                .iter()
                .map(|cue| format!("{}({})", cue.value, cue.cues.join(",")))
                .collect::<Vec<_>>()
                .join("|"),
        ),
        (_, "parent_id" | "section_id") => centraid_domain::action::reference(kind, field.name)
            .map(|reference| reference.targets.join("|")),
        ("workout", "moving_s" | "distance_m") => field.unit.map(str::to_owned),
        (_, "items") => Some("list".to_owned()),
        _ => match &field_type {
            FieldType::Enum(values) => format_enum_with_cues(kind, field.name, values),
            _ => None,
        },
    };
    FieldCard {
        name: field.name.to_owned(),
        field_type,
        required: field.required,
        cue,
    }
}

fn action_card(action: &WriteAction) -> ActionCard {
    let decl = action.decl;
    let destructive = matches!(decl.confirm, Confirm::Outlined | Confirm::Owner)
        || matches!(decl.inverse, Inverse::None)
        || matches!(decl.verb, "delete" | "purge" | "empty_trash" | "remove");
    ActionCard {
        op: action.op.clone(),
        app: app_for_kind(decl.kind),
        command: decl.command.to_owned(),
        gloss: action_gloss(decl, &action.op),
        destructive,
        fields: action
            .fields
            .iter()
            .map(|field| action_field(decl.kind, field))
            .collect(),
    }
}

fn app_for_kind(kind: &str) -> String {
    if let Some(chat_kind) = CHAT_KINDS.iter().find(|k| k.id == kind) {
        return chat_kind.app.to_owned();
    }
    match kind {
        "touch" | "person" | "contact_point" => "people",
        "event" | "reminder" | "calendar" => "calendar",
        "task" | "task_list" => "reminders",
        "note" | "notebook" => "notes",
        "document" | "folder" => "docs",
        "photo" | "album" => "photos",
        "account" | "budget" | "category" | "checkpoint" | "rule" | "transaction" => "money",
        "workout" | "measurement" | "reading" => "health",
        _ => "vault",
    }
    .to_owned()
}

fn format_enum_with_cues(kind: &str, field_name: &str, values: &[String]) -> Option<String> {
    let cues = enum_cues_for(kind, field_name);
    if cues.is_empty() {
        return None;
    }
    let parts: Vec<String> = values
        .iter()
        .map(|val| {
            if let Some(found) = cues.iter().find(|c| c.value == val) {
                format!("{}({})", val, found.cues.join(","))
            } else {
                val.clone()
            }
        })
        .collect();
    Some(parts.join("|"))
}

fn action_gloss(decl: &ActionDecl, op: &str) -> String {
    match op {
        "task.add" => "create task or reminder to-do".to_owned(),
        "task.reopen" => "uncheck or reopen completed task".to_owned(),
        "event.add" => "schedule calendar event or meeting".to_owned(),
        "touch.add" => "log past interaction with a person".to_owned(),
        "person.add_note" => "attach a note about a person".to_owned(),
        "container.add" => "create album, notebook, folder, list, or calendar".to_owned(),
        "entity.move" => "move item into another folder or parent".to_owned(),
        "transaction.add" => "log money expense, purchase, or income".to_owned(),
        "workout.add" => "log physical exercise or workout session".to_owned(),
        "reading.add" => "log body weight".to_owned(),
        "measurement.add" => "log a daily health figure".to_owned(),
        "note.append" => "add item or line to note or checklist".to_owned(),
        "note.remove_item" => "remove item from note or checklist".to_owned(),
        "note.toggle_item" => "check or uncheck item on checklist".to_owned(),
        "category.delete" => "delete category".to_owned(),
        _ => match decl.qualifier {
            Some(q) => format!("{} {} ({})", decl.verb.replace('_', " "), decl.kind, q),
            None => format!("{} {}", decl.verb.replace('_', " "), decl.kind),
        },
    }
}

fn default_guides() -> Vec<GuideCard> {
    vec![
        GuideCard {
            id: "locker.wall".to_owned(),
            app: "locker".to_owned(),
            title: "Open Locker".to_owned(),
            route: "@screen.locker".to_owned(),
            gloss: "open Locker for secrets, passwords, 2FA/TOTP codes, passkeys".to_owned(),
        },
        GuideCard {
            id: "locker.create".to_owned(),
            app: "locker".to_owned(),
            title: "Add to Locker".to_owned(),
            route: "@screen.locker.create".to_owned(),
            gloss: "create password secret or totp in Locker".to_owned(),
        },
        GuideCard {
            id: "locker.export".to_owned(),
            app: "locker".to_owned(),
            title: "Export Locker".to_owned(),
            route: "@screen.locker.export".to_owned(),
            gloss: "export sealed Locker items after owner check".to_owned(),
        },
        GuideCard {
            id: "backup.troubleshoot".to_owned(),
            app: "settings".to_owned(),
            title: "Backup Troubleshooting".to_owned(),
            route: "@screen.backup".to_owned(),
            gloss: "check sealed backup status and troubleshoot sync".to_owned(),
        },
        GuideCard {
            id: "gateway.setup".to_owned(),
            app: "settings".to_owned(),
            title: "Gateway Setup".to_owned(),
            route: "@screen.gateway".to_owned(),
            gloss: "pair or configure a centraid-gateway blind store".to_owned(),
        },
        GuideCard {
            id: "vault.restore".to_owned(),
            app: "settings".to_owned(),
            title: "Restore Vault".to_owned(),
            route: "@screen.restore".to_owned(),
            gloss: "restore vault from sealed backup recovery key".to_owned(),
        },
        GuideCard {
            id: "privacy.local_first".to_owned(),
            app: "settings".to_owned(),
            title: "Local-First Privacy".to_owned(),
            route: "@screen.privacy".to_owned(),
            gloss: "how on-device sovereign vault and privacy work".to_owned(),
        },
        GuideCard {
            id: "health.permissions".to_owned(),
            app: "health".to_owned(),
            title: "Health Permissions".to_owned(),
            route: "@screen.health.permissions".to_owned(),
            gloss: "manage Apple Health or Health Connect permissions".to_owned(),
        },
    ]
}
