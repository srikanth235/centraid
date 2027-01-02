use std::sync::OnceLock;

use centraid_domain::action::SemanticType;
use centraid_domain::chat::ColType;
use serde::{Deserialize, Serialize};

pub const PROTOCOL_HASH: &str = env!("CENTRAID_ASSIST_PROTOCOL");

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
    TextList(usize),
    RefList(usize),
    Splits(usize),
    Enum(Vec<String>),
}

impl From<SemanticType> for FieldType {
    fn from(ty: SemanticType) -> Self {
        match ty {
            SemanticType::Text => Self::Text,
            SemanticType::Bool => Self::Bool,
            SemanticType::Money => Self::Money,
            SemanticType::Number => Self::Number,
            SemanticType::Date | SemanticType::DateTime => Self::Date,
            SemanticType::Phone => Self::Phone,
            SemanticType::Email => Self::Email,
            SemanticType::ContactValue => Self::ContactValue,
            SemanticType::EntityRef => Self::EntityRef,
            SemanticType::SetRef => Self::Set,
            SemanticType::TextList(n) => Self::TextList(n),
            SemanticType::RefList(n) => Self::RefList(n),
            SemanticType::Splits(n) => Self::Splits(n),
            SemanticType::Enum(values) => {
                Self::Enum(values.iter().copied().map(str::to_owned).collect())
            }
        }
    }
}

impl From<ColType> for FieldType {
    fn from(ty: ColType) -> Self {
        match ty {
            ColType::Text => Self::Text,
            ColType::Bool => Self::Bool,
            ColType::Money => Self::Money,
            ColType::Number => Self::Number,
            ColType::Date => Self::Date,
            ColType::Id | ColType::LinkRef(_) => Self::EntityRef,
            ColType::Enum(values) => {
                Self::Enum(values.iter().copied().map(str::to_owned).collect())
            }
        }
    }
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
            FieldType::TextList(_) => "list".to_owned(),
            FieldType::RefList(_) => "[ref]".to_owned(),
            FieldType::Splits(_) => "[{category_id:ref,amount:money,flow:in|out,?memo}]".to_owned(),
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuideCard {
    pub id: String,
    pub app: String,
    pub title: String,
    pub route: String,
    pub gloss: String,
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
    pub fn compiled() -> Self {
        compiled_manifest().clone()
    }

    #[must_use]
    pub fn compute_catalog_hash(&self) -> String {
        let static_prefix =
            crate::schema::AssistSchema::from_catalog_unchecked(self).render_static_prefix();
        let dynamic_frame =
            crate::prompt::render_dynamic_prompt(&crate::prompt::PromptContext::default());
        let public_schema = (
            &self.actions,
            &self.reads,
            &self.guides,
            &static_prefix,
            &dynamic_frame,
        );
        let bytes = serde_json::to_vec(&public_schema)
            .expect("a manifest contains only serializable words, lists and flags");
        blake3::hash(&bytes).to_hex().to_string()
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
}

#[must_use]
pub fn compiled_manifest() -> &'static CatalogManifest {
    static MANIFEST: OnceLock<CatalogManifest> = OnceLock::new();
    MANIFEST.get_or_init(crate::catalogue::from_domain)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compiled_manifest_renders_full_static_catalog_and_delta() {
        let catalog = compiled_manifest();
        assert_eq!(catalog.actions.len(), 62);
        assert_eq!(catalog.reads.len(), 17);
        assert_eq!(catalog.guides.len(), 8);
        for excluded in [
            "goal.add",
            "medicine.add",
            "document.add/pdf",
            "document.add/file",
            "txn.restore_repeat/add",
            "widget.add",
            "widget.edit",
        ] {
            assert!(
                catalog.action(excluded).is_none(),
                "expected {excluded} to stay excluded as screen handoff"
            );
        }
        for retained in [
            "txn.link_transfer",
            "person.add_date",
            "place.add",
            "touch.edit",
        ] {
            assert!(
                catalog.action(retained).is_some(),
                "expected active in-chat op {retained} to remain included"
            );
        }
        assert!(catalog.read("locker_item").is_none());
        assert!(catalog.guide("locker.wall").is_some());
        assert!(catalog.guide("gateway.setup").is_some());
        let edit = catalog.action("task.edit").expect("task.edit action");
        assert!(edit.fields.iter().all(|field| !matches!(
            field.name.as_str(),
            "parent_id" | "starred" | "expected_starred_at"
        )));

        let touch = catalog.action("touch.add").expect("touch.add action");
        let rendered = touch.render_micro_card();
        assert!(
            rendered.contains("met-up(coffee,lunch,dinner,met)"),
            "expected touch cue in micro-card: {rendered}"
        );

        let full = crate::prompt::render_static_prefix();
        assert_eq!(catalog.compute_catalog_hash(), catalog.catalog_hash);
        let (_, body) = full.split_once("\nKINDS:\n").unwrap();
        let (kinds_sec, rest) = body.split_once("\nOPS:\n").unwrap();
        let (ops_sec, rest) = rest.split_once("\nGUIDES (OPEN(\"<id>\")):\n").unwrap();
        let (guides_sec, _) = rest.split_once("\nEXAMPLES:\n").unwrap();
        for action in &catalog.actions {
            let capability = centraid_domain::chat::kinds().iter().find_map(|kind| {
                [('A', kind.add), ('E', kind.edit)]
                    .into_iter()
                    .find_map(|(tag, op)| {
                        op.filter(|op| op.op == action.op).map(|_| (kind.id, tag))
                    })
            });
            if let Some((kind, tag)) = capability {
                let want = if tag == 'A' { "A" } else { "E" };
                assert!(
                    kinds_sec.lines().any(|line| {
                        let mut parts = line.split_whitespace();
                        parts.next() == Some(kind)
                            && parts.next().is_some_and(|caps| {
                                caps.trim_matches(['[', ']']).split(',').any(|c| c == want)
                            })
                    }),
                    "missing {}",
                    action.op
                );
            } else {
                assert!(
                    ops_sec.lines().any(|line| line
                        .split_once('(')
                        .is_some_and(|(names, _)| names.split('|').any(|n| n == action.op))),
                    "missing {}",
                    action.op
                );
            }
        }
        for read in &catalog.reads {
            assert!(
                kinds_sec
                    .lines()
                    .any(|line| line.split_whitespace().next() == Some(&read.kind)),
                "missing {}",
                read.kind
            );
        }
        for guide in &catalog.guides {
            assert!(
                guides_sec.contains(&format!("{} //", guide.id)),
                "missing {}",
                guide.id
            );
        }
        use crate::prompt::{PromptContext, render_dynamic_prompt};
        assert!(!render_dynamic_prompt(&PromptContext::default()).contains("EXTRA_ACTIONS:"));

        let mut extended = catalog.clone();
        extended.actions.push(ActionCard {
            op: "habit.check_in".to_owned(),
            app: "habits".to_owned(),
            command: "habit.check_in".to_owned(),
            gloss: "record daily habit check-in".to_owned(),
            destructive: false,
            fields: vec![FieldCard {
                name: "habit".to_owned(),
                field_type: FieldType::Text,
                required: true,
                cue: None,
            }],
        });
        let delta = render_dynamic_prompt(&PromptContext {
            extra_actions: &extended.actions[catalog.actions.len()..],
            ..PromptContext::default()
        });
        assert!(delta.starts_with("<|im_start|>user\nEXTRA_ACTIONS:\n"));
        assert!(delta.contains("habit.check_in(habit:text)"));
    }

    #[test]
    fn catalog_hash_tracks_rendered_prompt_changes() {
        let base = CatalogManifest::compiled();
        assert_eq!(
            base.compute_catalog_hash(),
            compiled_manifest().catalog_hash
        );

        let mut guide_changed = base.clone();
        guide_changed.guides[0].gloss.push('!');
        assert_ne!(guide_changed.compute_catalog_hash(), base.catalog_hash);

        let mut field_changed = base.clone();
        field_changed.actions[0].fields[0].name.push_str("_x");
        assert_ne!(field_changed.compute_catalog_hash(), base.catalog_hash);
    }
}
