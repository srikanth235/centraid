use std::sync::OnceLock;

use centraid_domain::chat::siblings_for_kind;
use serde::{Deserialize, Serialize};

pub use crate::hashes::{CATALOG_HASH, PROTOCOL_HASH};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum FieldType {
    Text,
    Date,
    Money,
    Number,
    Phone,
    Email,
    ContactValue,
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
            FieldType::ContactValue => "phone|email|text".to_owned(),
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
        if slots.is_empty() {
            format!("find({}) // {}", self.kind, self.gloss)
        } else {
            format!(
                "find({}, {}) // {}",
                self.kind,
                slots.join(", "),
                self.gloss
            )
        }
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
        format!("open(\"{}\") // {}", self.id, self.gloss)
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
        compiled_manifest().clone()
    }

    #[must_use]
    pub fn compute_catalog_hash(&self) -> String {
        let public_schema = (
            &self.actions,
            &self.reads,
            &self.guides,
            centraid_domain::chat::STRUCTURAL_SIBLINGS,
            centraid_domain::chat::OPERATION_CUES,
        );
        let bytes = serde_json::to_vec(&public_schema)
            .expect("a manifest contains only serializable words, lists and flags");
        blake3::hash(&bytes).to_hex().to_string()
    }

    #[must_use]
    pub fn action(&self, op: &str) -> Option<&ActionCard> {
        self.actions.iter().find(|a| a.op == op || a.command == op)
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
        siblings_for_kind(if kind == "txn" { "transaction" } else { kind })
            .iter()
            .copied()
            .filter(|sib| self.actions.iter().any(|a| a.op == *sib))
            .collect()
    }
}

#[must_use]
pub fn compiled_manifest() -> &'static CatalogManifest {
    static MANIFEST: OnceLock<CatalogManifest> = OnceLock::new();
    MANIFEST.get_or_init(|| {
        serde_json::from_slice(crate::hashes::CATALOG_JSON)
            .expect("build-time catalog JSON must decode")
    })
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
