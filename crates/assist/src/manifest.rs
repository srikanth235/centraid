use std::collections::BTreeSet;
use std::sync::OnceLock;

use centraid_domain::action::{ActionDecl, Confirm, Inverse, Ty};
use centraid_domain::chat::{ChatKind, KINDS as CHAT_KINDS, enum_cues_for, siblings_for_kind};
use serde::{Deserialize, Serialize};

include!(concat!(env!("OUT_DIR"), "/assist_hashes.rs"));

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum FieldType {
    Text,
    Date,
    Money,
    Number,
    Phone,
    Email,
    Bool,
    EntityRef,
    Set,
    Enum(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldCard {
    pub name: String,
    pub field_type: FieldType,
    pub required: bool,
    pub cue: Option<String>,
}

impl FieldCard {
    #[must_use]
    pub fn render_slot(&self) -> String {
        let prefix = if self.required { "" } else { "?" };
        let ty = match &self.field_type {
            FieldType::Text => "text".to_owned(),
            FieldType::Date => "date".to_owned(),
            FieldType::Money => "money".to_owned(),
            FieldType::Number => "num".to_owned(),
            FieldType::Phone => "phone".to_owned(),
            FieldType::Email => "email".to_owned(),
            FieldType::Bool => "bool".to_owned(),
            FieldType::EntityRef => "ref".to_owned(),
            FieldType::Set => "set".to_owned(),
            FieldType::Enum(values) => {
                if let Some(cue) = &self.cue {
                    format!("enum[{cue}]")
                } else {
                    format!("enum[{}]", values.join("|"))
                }
            }
        };
        if matches!(self.field_type, FieldType::Enum(_)) {
            format!("{prefix}{}:{ty}", self.name)
        } else if let Some(cue) = &self.cue {
            format!("{prefix}{}:{ty}({cue})", self.name)
        } else {
            format!("{prefix}{}:{ty}", self.name)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionCard {
    pub op: String,
    pub app: String,
    pub command: String,
    pub gloss: String,
    pub destructive: bool,
    pub fields: Vec<FieldCard>,
}

impl ActionCard {
    #[must_use]
    pub fn render_micro_card(&self) -> String {
        let slots: Vec<String> = self.fields.iter().map(FieldCard::render_slot).collect();
        format!("{}({}) // {}", self.op, slots.join(", "), self.gloss)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadCard {
    pub kind: String,
    pub app: String,
    pub gloss: String,
    pub fields: Vec<FieldCard>,
}

impl ReadCard {
    #[must_use]
    pub fn render_micro_card(&self) -> String {
        let slots: Vec<String> = self.fields.iter().map(FieldCard::render_slot).collect();
        format!("{}({}) // {}", self.kind, slots.join(", "), self.gloss)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuideCard {
    pub id: String,
    pub app: String,
    pub title: String,
    pub route: String,
    pub gloss: String,
}

impl GuideCard {
    #[must_use]
    pub fn render_micro_card(&self) -> String {
        format!("guide {} route={} // {}", self.id, self.route, self.gloss)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogManifest {
    pub protocol_hash: String,
    pub catalog_hash: String,
    pub actions: Vec<ActionCard>,
    pub reads: Vec<ReadCard>,
    pub guides: Vec<GuideCard>,
}

impl CatalogManifest {
    #[must_use]
    pub fn empty() -> Self {
        Self {
            protocol_hash: PROTOCOL_HASH.to_owned(),
            catalog_hash: CATALOG_HASH.to_owned(),
            actions: Vec::new(),
            reads: Vec::new(),
            guides: Vec::new(),
        }
    }

    #[must_use]
    pub fn compiled() -> Self {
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
        Self {
            protocol_hash: PROTOCOL_HASH.to_owned(),
            catalog_hash: CATALOG_HASH.to_owned(),
            actions,
            reads,
            guides,
        }
    }

    #[must_use]
    pub fn compute_catalog_hash(&self) -> String {
        let mut hasher = blake3::Hasher::new();
        for action in &self.actions {
            hasher.update(b"act:");
            hasher.update(action.op.as_bytes());
            hasher.update(b":");
            hasher.update(action.command.as_bytes());
            for field in &action.fields {
                hasher.update(b"|");
                hasher.update(field.name.as_bytes());
                hasher.update(if field.required { b":req" } else { b":opt" });
                hasher.update(field.render_slot().as_bytes());
            }
            hasher.update(b"\n");
        }
        for read in &self.reads {
            hasher.update(b"read:");
            hasher.update(read.kind.as_bytes());
            for field in &read.fields {
                hasher.update(b"|");
                hasher.update(field.render_slot().as_bytes());
            }
            hasher.update(b"\n");
        }
        for guide in &self.guides {
            hasher.update(b"guide:");
            hasher.update(guide.id.as_bytes());
            hasher.update(b":");
            hasher.update(guide.route.as_bytes());
            hasher.update(b"\n");
        }
        hasher.finalize().to_hex().to_string()
    }

    #[must_use]
    pub fn action(&self, op: &str) -> Option<&ActionCard> {
        self.actions.iter().find(|a| a.op == op)
    }

    #[must_use]
    pub fn read(&self, kind: &str) -> Option<&ReadCard> {
        self.reads.iter().find(|r| r.kind == kind)
    }

    #[must_use]
    pub fn guide(&self, id: &str) -> Option<&GuideCard> {
        self.guides.iter().find(|g| g.id == id)
    }

    #[must_use]
    pub fn siblings_for(&self, op: &str) -> Vec<&'static str> {
        let kind = op.split('.').next().unwrap_or(op);
        siblings_for_kind(kind)
            .iter()
            .copied()
            .filter(|sib| self.actions.iter().any(|a| a.op == *sib))
            .collect()
    }
}

#[must_use]
pub fn compiled_manifest() -> &'static CatalogManifest {
    static MANIFEST: OnceLock<CatalogManifest> = OnceLock::new();
    MANIFEST.get_or_init(CatalogManifest::compiled)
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
        "account" | "budget" | "category" | "checkpoint" | "rule" | "transaction" => "money",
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
            if !cues.is_empty() {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compiled_manifest_contains_domain_cards_cues_siblings_and_guides_without_locker_reads() {
        let catalog = compiled_manifest();
        assert!(!catalog.actions.is_empty());
        assert!(!catalog.reads.is_empty());
        assert_eq!(catalog.guides.len(), 8);
        assert!(catalog.read("locker_item").is_none());
        assert!(catalog.guide("locker.wall").is_some());
        assert!(catalog.guide("gateway.setup").is_some());

        let touch = catalog.action("touch.log").expect("touch.log action");
        let rendered = touch.render_micro_card();
        assert!(
            rendered.contains("in_person(coffee,lunch,dinner,met)"),
            "expected enum cue in micro-card: {rendered}"
        );

        let siblings = catalog.siblings_for("event.add");
        assert!(siblings.contains(&"event.add_guest"));
        assert!(siblings.contains(&"reminder.add"));
    }
}
