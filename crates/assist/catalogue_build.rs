use crate::manifest::{ActionCard, CatalogManifest, FieldCard, FieldType, GuideCard, ReadCard};
use centraid_domain::action::{ActionDecl, Confirm, Inverse, Ty};
use centraid_domain::chat::{ChatKind, KINDS as CHAT_KINDS, enum_cues_for};
use std::collections::BTreeSet;

pub(super) fn from_domain() -> CatalogManifest {
    let mut actions = Vec::new();
    let mut seen_ops = BTreeSet::new();
    for decl in centraid_domain::ACTIONS {
        // Locker secrets are strictly confined behind guide routes, never direct actions.
        if decl.kind == "locker" || decl.kind == "locker_item" {
            continue;
        }
        let op = decl.name();
        if !seen_ops.insert(op.clone()) {
            continue;
        }
        actions.push(action_card_from_decl(decl, op));
    }

    let mut reads = Vec::new();
    for kind in CHAT_KINDS {
        // Locker items never enter query reads or prompts.
        if kind.id == "locker_item" {
            continue;
        }
        reads.push(read_card_from_kind(kind));
    }

    let guides = default_guides();
    CatalogManifest {
        protocol_hash: String::new(),
        catalog_hash: String::new(),
        actions,
        reads,
        guides,
    }
}

fn app_for_kind(kind: &str) -> String {
    if let Some(chat_kind) = CHAT_KINDS.iter().find(|k| k.id == kind || k.entity == kind) {
        return chat_kind.app.to_owned();
    }
    match kind {
        "touch" | "person" | "contact_point" => "people",
        "event" | "reminder" | "calendar" => "calendar",
        "task" | "list" => "reminders",
        "note" | "notebook" => "notes",
        "document" | "folder" => "docs",
        "photo" | "album" => "photos",
        "account" | "budget" | "category" | "checkpoint" | "rule" | "transaction" | "txn" => {
            "money"
        }
        "workout" | "daily_figure" | "measurement" => "health",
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

fn infer_action_field(decl: &ActionDecl, name: &str, ty: Ty, required: bool) -> FieldCard {
    let cues = enum_cues_for(decl.kind, name);
    let (field_type, cue) = match ty {
        Ty::OneOf(vals) | Ty::NullableOneOf(vals) => {
            let list: Vec<String> = vals.iter().map(|v| (*v).to_owned()).collect();
            let rendered_cue = format_enum_with_cues(decl.kind, name, &list);
            (FieldType::Enum(list), rendered_cue)
        }
        Ty::Bool => (FieldType::Bool, None),
        Ty::Int | Ty::Num => {
            if name.ends_with("_minor") || name == "amount" || name == "balance" {
                (FieldType::Money, None)
            } else {
                (FieldType::Number, None)
            }
        }
        Ty::List => {
            if matches!(name, "people" | "ids" | "guests" | "tags") {
                (FieldType::EntityRef, None)
            } else {
                (FieldType::Text, None)
            }
        }
        Ty::Text | Ty::NullableText | Ty::Object => {
            if decl.command == "person.save_contact_point" && name == "value" {
                (FieldType::ContactValue, None)
            } else if !cues.is_empty() {
                let list: Vec<String> = cues.iter().map(|c| c.value.to_owned()).collect();
                let rendered_cue = format_enum_with_cues(decl.kind, name, &list);
                (FieldType::Enum(list), rendered_cue)
            } else if name == "phone" || name.ends_with("_phone") {
                (FieldType::Phone, None)
            } else if name == "email" || name.ends_with("_email") {
                (FieldType::Email, None)
            } else if matches!(
                name,
                "starts"
                    | "ends"
                    | "due"
                    | "day"
                    | "date"
                    | "month"
                    | "opening_on"
                    | "occurred_at"
                    | "posted_on"
                    | "remind_at"
            ) || name.ends_with("_at")
                || name.ends_with("_on")
            {
                (FieldType::Date, None)
            } else if name == "id"
                || name == "from"
                || name == "to"
                || name == "target"
                || name == "source"
                || name.ends_with("_id")
            {
                (FieldType::EntityRef, None)
            } else {
                (FieldType::Text, None)
            }
        }
    };

    FieldCard {
        name: name.to_owned(),
        field_type,
        required,
        cue,
    }
}

fn action_card_from_decl(decl: &ActionDecl, op: String) -> ActionCard {
    let fields: Vec<FieldCard> = decl
        .input
        .iter()
        .filter(|f| !f.minted && f.name != "expected_rev" && f.name != "expected_current")
        .map(|f| infer_action_field(decl, f.name, f.ty, f.required))
        .collect();

    let destructive = matches!(decl.confirm, Confirm::Outlined | Confirm::Owner)
        || matches!(decl.inverse, Inverse::None)
        || matches!(decl.verb, "delete" | "purge" | "empty_trash" | "remove");

    let gloss = match decl.qualifier {
        Some(q) => format!("{} {} ({})", decl.verb.replace('_', " "), decl.kind, q),
        None => format!("{} {}", decl.verb.replace('_', " "), decl.kind),
    };

    ActionCard {
        op,
        app: app_for_kind(decl.kind),
        command: decl.command.to_owned(),
        gloss,
        destructive,
        fields,
    }
}

fn read_card_from_kind(kind: &ChatKind) -> ReadCard {
    let mut fields = Vec::new();
    if let Some((date_name, _)) = kind.date {
        fields.push(FieldCard {
            name: date_name.replace(' ', "_"),
            field_type: FieldType::Date,
            required: false,
            cue: None,
        });
    }
    for f in kind.fields {
        let (field_type, cue) = match f.kind {
            "date" => (FieldType::Date, None),
            "money" => (FieldType::Money, None),
            "number" => (FieldType::Number, f.unit.map(str::to_owned)),
            "bool" => (FieldType::Bool, None),
            "enum" => {
                let vals: Vec<String> = f.values.iter().map(|(m, _)| (*m).to_owned()).collect();
                let cue = format_enum_with_cues(kind.id, f.name, &vals);
                (FieldType::Enum(vals), cue)
            }
            _ => (FieldType::Text, None),
        };
        fields.push(FieldCard {
            name: f.name.to_owned(),
            field_type,
            required: false,
            cue,
        });
    }
    fields.push(FieldCard {
        name: "within".to_owned(),
        field_type: FieldType::Set,
        required: false,
        cue: None,
    });
    fields.push(FieldCard {
        name: "exclude".to_owned(),
        field_type: FieldType::EntityRef,
        required: false,
        cue: None,
    });

    ReadCard {
        kind: kind.id.to_owned(),
        app: kind.app.to_owned(),
        gloss: format!("find or filter {}", kind.plural),
        fields,
    }
}

fn default_guides() -> Vec<GuideCard> {
    vec![
        GuideCard {
            id: "locker.wall".to_owned(),
            app: "locker".to_owned(),
            title: "Open Locker".to_owned(),
            route: "@screen.locker".to_owned(),
            gloss: "open Locker for secrets passwords passkeys".to_owned(),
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
