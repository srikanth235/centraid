use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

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
        let public_schema = (&self.actions, &self.reads, &self.guides);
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
    pub fn render_static_catalog(&self) -> String {
        const COMMON_READ: [&str; 6] = ["id", "query", "updated", "tag", "within", "exclude"];
        let mut counts: HashMap<String, usize> = HashMap::new();
        let mut order: Vec<String> = Vec::new();
        for field in self
            .actions
            .iter()
            .flat_map(|a| a.fields.iter())
            .chain(self.reads.iter().flat_map(|r| r.fields.iter()))
        {
            if let Some(spec) = enum_spec(field) {
                if !counts.contains_key(&spec) {
                    order.push(spec.clone());
                }
                *counts.entry(spec).or_insert(0) += 1;
            }
        }

        let mut shared: HashMap<String, String> = HashMap::new();
        let mut enum_defs = Vec::new();
        for spec in order {
            if counts.get(&spec).copied().unwrap_or(0) >= 2 {
                let tag = format!("E{}", enum_defs.len() + 1);
                enum_defs.push(format!("{tag}=enum[{spec}]"));
                shared.insert(spec, tag);
            }
        }

        let mut lines =
            Vec::with_capacity(self.actions.len() + self.reads.len() + self.guides.len() + 3);
        lines.push("LEGEND: *=required, untyped=text d=date m=money n=num r=ref b=bool s=set p=phone e=email c=phone|email|text".to_owned());
        lines.push(
            "FIND_COMMON: id:r,query,updated:d(edited,modified),tag,within:s,exclude:r".to_owned(),
        );
        if !enum_defs.is_empty() {
            lines.push(format!("ENUMS: {}", enum_defs.join("; ")));
        }
        for action in &self.actions {
            let slots: Vec<String> = action
                .fields
                .iter()
                .map(|f| render_compact_slot(f, &shared))
                .collect();
            let base = format!("{}({})", action.op, slots.join(","));
            if is_tautological_action_gloss(&action.op, &action.gloss) {
                lines.push(base);
            } else {
                lines.push(format!("{base} // {}", action.gloss));
            }
        }
        for read in &self.reads {
            let has_all_common = COMMON_READ
                .iter()
                .all(|c| read.fields.iter().any(|f| f.name == *c));
            let slots: Vec<String> = read
                .fields
                .iter()
                .filter(|f| {
                    !has_all_common
                        || !COMMON_READ.contains(&f.name.as_str())
                        || (f.name == "tag" && f.cue.is_some())
                })
                .map(|f| render_compact_slot(f, &shared))
                .collect();
            let base = if slots.is_empty() {
                format!("find({})", read.kind)
            } else {
                format!("find({},{})", read.kind, slots.join(","))
            };
            if read.gloss.is_empty() || read.gloss.starts_with("find or filter ") {
                lines.push(base);
            } else {
                lines.push(format!("{base} // {}", read.gloss));
            }
        }
        for guide in &self.guides {
            lines.push(guide.render_micro_card());
        }
        lines.join("\n")
    }

    #[must_use]
    pub fn render_extra_tools_delta(&self, base: &Self) -> String {
        let mut extra = Vec::new();
        for action in &self.actions {
            if base.action(&action.op) != Some(action) {
                extra.push(action.render_micro_card());
            }
        }
        for read in &self.reads {
            if base.read(&read.kind) != Some(read) {
                extra.push(read.render_micro_card());
            }
        }
        for guide in &self.guides {
            if base.guide(&guide.id) != Some(guide) {
                extra.push(guide.render_micro_card());
            }
        }
        if extra.is_empty() {
            String::new()
        } else {
            format!("EXTRA_TOOLS:\n{}", extra.join("\n"))
        }
    }
}

fn enum_spec(field: &FieldCard) -> Option<String> {
    if let FieldType::Enum(values) = &field.field_type {
        Some(field.cue.clone().unwrap_or_else(|| values.join("|")))
    } else {
        None
    }
}

fn render_compact_slot(field: &FieldCard, shared: &HashMap<String, String>) -> String {
    let req = if field.required { "*" } else { "" };
    if let Some(spec) = enum_spec(field) {
        return if let Some(tag) = shared.get(&spec) {
            format!("{req}{}:{tag}", field.name)
        } else {
            format!("{req}{}:enum[{spec}]", field.name)
        };
    }
    let cue = match field.cue.as_deref() {
        Some("before" | "after") | None => None,
        Some(c) => Some(c),
    };
    if matches!(field.field_type, FieldType::Text) {
        return if let Some(c) = cue {
            format!("{req}{}({c})", field.name)
        } else {
            format!("{req}{}", field.name)
        };
    }
    let ty = match &field.field_type {
        FieldType::Date => "d",
        FieldType::Money => "m",
        FieldType::Number => "n",
        FieldType::Phone => "p",
        FieldType::Email => "e",
        FieldType::ContactValue => "c",
        FieldType::Bool => "b",
        FieldType::EntityRef => "r",
        FieldType::Set => "s",
        FieldType::Text | FieldType::Enum(_) => unreachable!(),
    };
    if let Some(c) = cue {
        format!("{req}{}:{ty}({c})", field.name)
    } else {
        format!("{req}{}:{ty}", field.name)
    }
}

fn word_tokens(s: &str) -> HashSet<String> {
    s.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_ascii_lowercase)
        .collect()
}

pub(crate) fn is_tautological_action_gloss(op: &str, gloss: &str) -> bool {
    let mut op_toks = word_tokens(op);
    if op_toks.contains("txn") {
        op_toks.insert("transaction".to_owned());
    }
    if op_toks.contains("transaction") {
        op_toks.insert("txn".to_owned());
    }
    let stopwords = [
        "a", "an", "the", "of", "for", "to", "in", "on", "by", "with", "or", "and",
    ];
    let g_toks = word_tokens(gloss);
    g_toks
        .iter()
        .filter(|w| !stopwords.contains(&w.as_str()))
        .all(|w| op_toks.contains(w))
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
    fn compiled_manifest_renders_full_static_catalog_and_delta() {
        let catalog = compiled_manifest();
        assert_eq!(catalog.actions.len(), 69);
        assert_eq!(catalog.reads.len(), 17);
        assert_eq!(catalog.guides.len(), 8);
        for excluded in [
            "goal.add",
            "medicine.add",
            "document.create_pdf",
            "transaction.restore_repeat/add",
            "vault.add_item/widget",
        ] {
            assert!(
                catalog.action(excluded).is_none(),
                "expected {excluded} to stay excluded as screen handoff"
            );
        }
        for retained in [
            "transaction.link_transfer",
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

        let touch = catalog.action("touch.log").expect("touch.log action");
        let rendered = touch.render_micro_card();
        assert!(
            rendered.contains("in_person(coffee,lunch,dinner,met)"),
            "expected enum cue in micro-card: {rendered}"
        );

        let full = catalog.render_static_catalog();
        assert!(full.contains("ENUMS: E1=enum["));
        for action in &catalog.actions {
            assert!(
                full.contains(&format!("{}(", action.op)),
                "missing {}",
                action.op
            );
        }
        for read in &catalog.reads {
            assert!(
                full.contains(&format!("find({}", read.kind)),
                "missing {}",
                read.kind
            );
        }
        for guide in &catalog.guides {
            assert!(
                full.contains(&format!("open(\"{}\")", guide.id)),
                "missing {}",
                guide.id
            );
        }
        assert!(catalog.render_extra_tools_delta(catalog).is_empty());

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
        let delta = extended.render_extra_tools_delta(catalog);
        assert!(delta.starts_with("EXTRA_TOOLS:\n"));
        assert!(delta.contains("habit.check_in(habit:text)"));
    }
}

pub(crate) fn input_name<'a>(op: &str, name: &'a str) -> &'a str {
    v35_fields(op)
        .iter()
        .find_map(|&(spoken, input)| (spoken == name).then_some(input))
        .unwrap_or(name)
}

pub(crate) fn v35_fields(op: &str) -> &'static [(&'static str, &'static str)] {
    match op {
        "rule.add" | "rule.edit" => &[
            ("match", "match_mode"),
            ("text", "match_text"),
            ("min", "min_minor"),
            ("max", "max_minor"),
        ],
        "transaction.split" => &[("parts", "splits")],
        _ => &[],
    }
}
