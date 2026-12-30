use std::collections::{BTreeMap, BTreeSet};

use centraid_domain::action::{field_label, slot_prompt};
use serde::{Deserialize, Serialize};

use crate::ground::AmbiguousGroup;
use crate::manifest::{CatalogManifest, FieldType};
use crate::state::{ProposalField, ProposalOption, SessionState};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Handle {
    Date(String),
    Money(String),
    Number(String),
    Phone(String),
    Email(String),
    Entity(String),
    Ambiguous(String),
    Set(String),
    Reply(String),
    ChainRef(u8),
}

impl Handle {
    #[must_use]
    pub fn as_str(&self) -> String {
        match self {
            Self::Date(s)
            | Self::Money(s)
            | Self::Number(s)
            | Self::Phone(s)
            | Self::Email(s)
            | Self::Entity(s)
            | Self::Ambiguous(s)
            | Self::Set(s)
            | Self::Reply(s) => s.clone(),
            Self::ChainRef(n) => format!("${n}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SlotValue {
    Handle(Handle),
    HandleList(Vec<Handle>),
    Find(Box<ReadPlan>),
    Enum(String),
    Bool(bool),
    Text(String),
    Json(serde_json::Value),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActCall {
    pub op: String,
    pub slots: BTreeMap<String, SlotValue>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadPlan {
    pub kind: String,
    pub within: Option<Handle>,
    pub exclude: Vec<Handle>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclude_queries: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclude_ids: Vec<String>,
    pub filters: BTreeMap<String, SlotValue>,
    pub sort: Option<String>,
    pub limit: Option<u32>,
    pub group_by: Option<String>,
    pub aggregate: Option<String>,
    pub agg_field: Option<String>,
    pub page: Option<u32>,
    #[serde(default)]
    pub marks_free_time: bool,
}

#[must_use]
pub fn editor_route_for_op(op: &str, catalog: &CatalogManifest) -> Option<String> {
    let card = catalog.action(op)?;
    let kind = op.split('.').next().unwrap_or(op);
    Some(format!("@screen.{}.{kind}", card.app))
}

#[must_use]
pub fn build_proposal_fields(
    calls: &[ActCall],
    ambiguous: &[AmbiguousGroup],
    state: &SessionState,
    catalog: &CatalogManifest,
) -> Vec<ProposalField> {
    let mut fields = Vec::new();
    for (step_idx, call) in calls.iter().enumerate() {
        let kind = call.op.split('.').next().unwrap_or(&call.op);
        let card = catalog.action(&call.op);
        let mut seen = BTreeSet::new();

        if let Some(card) = card {
            for fc in &card.fields {
                let bound = call.slots.get(&fc.name);
                if bound.is_none() && !fc.required {
                    continue;
                }
                seen.insert(fc.name.clone());
                let (display_value, missing, amb, question, options) = match bound {
                    None => {
                        let opts = match &fc.field_type {
                            FieldType::Enum(values) => values
                                .iter()
                                .take(4)
                                .map(|val| ProposalOption {
                                    id: format!("slot_{step_idx}_{}_{val}", fc.name),
                                    label: val.replace('_', " "),
                                    value: format!("{step_idx}:{}={val}", fc.name),
                                })
                                .collect(),
                            FieldType::Bool => ["true", "false"]
                                .iter()
                                .map(|b| ProposalOption {
                                    id: format!("slot_{step_idx}_{}_{b}", fc.name),
                                    label: if *b == "true" { "Yes" } else { "No" }.to_owned(),
                                    value: format!("{step_idx}:{}={b}", fc.name),
                                })
                                .collect(),
                            FieldType::EntityRef => state
                                .salience_ring
                                .iter()
                                .filter(|e| {
                                    !e.deleted && reference_accepts(kind, &fc.name, &e.kind)
                                })
                                .take(3)
                                .map(|ent| ProposalOption {
                                    id: format!("slot_{step_idx}_{}_{}", fc.name, ent.entity_id),
                                    label: ent.title.clone(),
                                    value: format!(
                                        "{step_idx}:{}=entity:{}",
                                        fc.name, ent.entity_id
                                    ),
                                })
                                .collect(),
                            _ => Vec::new(),
                        };
                        (
                            String::new(),
                            true,
                            false,
                            slot_prompt(kind, &fc.name).to_owned(),
                            opts,
                        )
                    }
                    Some(SlotValue::Handle(Handle::Ambiguous(amb_handle))) => {
                        let (q, opts) = ambiguous_prompt_and_options(
                            step_idx, &fc.name, None, amb_handle, kind, ambiguous,
                        );
                        (String::new(), true, true, q, opts)
                    }
                    Some(SlotValue::HandleList(list))
                        if list.iter().any(|h| matches!(h, Handle::Ambiguous(_))) =>
                    {
                        let first_amb = list.iter().enumerate().find_map(|(i, h)| {
                            if let Handle::Ambiguous(ah) = h {
                                Some((i, ah.as_str()))
                            } else {
                                None
                            }
                        });
                        let (q, opts) = if let Some((idx, ah)) = first_amb {
                            ambiguous_prompt_and_options(
                                step_idx,
                                &fc.name,
                                Some(idx),
                                ah,
                                kind,
                                ambiguous,
                            )
                        } else {
                            (slot_prompt(kind, &fc.name).to_owned(), Vec::new())
                        };
                        (
                            display_slot_value(bound.unwrap(), state),
                            true,
                            true,
                            q,
                            opts,
                        )
                    }
                    Some(val) => (
                        display_slot_value(val, state),
                        false,
                        false,
                        String::new(),
                        Vec::new(),
                    ),
                };
                fields.push(ProposalField {
                    step_idx,
                    name: fc.name.clone(),
                    label: human_field_label(&fc.name),
                    display_value,
                    missing,
                    ambiguous: amb,
                    question,
                    options,
                });
            }
        }

        for (key, val) in &call.slots {
            if seen.contains(key) {
                continue;
            }
            fields.push(ProposalField {
                step_idx,
                name: key.clone(),
                label: human_field_label(key),
                display_value: display_slot_value(val, state),
                missing: false,
                ambiguous: false,
                question: String::new(),
                options: Vec::new(),
            });
        }
    }
    fields
}

fn human_field_label(name: &str) -> String {
    let label = field_label(name);
    if label != "Field" {
        return label.to_owned();
    }
    let trimmed = name.trim_end_matches("_id").replace('_', " ");
    let mut chars = trimmed.chars();
    match chars.next() {
        Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
        None => "Field".to_owned(),
    }
}

fn format_display_iso(raw: &str) -> Option<String> {
    let s = raw.trim();
    if s.len() >= 10
        && s.as_bytes()[4] == b'-'
        && s.as_bytes()[7] == b'-'
        && let Ok(d) = s[..10].parse::<jiff::civil::Date>()
    {
        let day = format!(
            "{} {} {} {}",
            d.strftime("%a"),
            d.day(),
            d.strftime("%b"),
            d.year()
        );
        if s.len() >= 16 && s.as_bytes()[10] == b'T' && s.as_bytes()[13] == b':' {
            return Some(format!("{day}, {}", &s[11..16]));
        }
        if s.len() == 10 {
            return Some(day);
        }
    }
    None
}

#[must_use]
pub fn display_slot_value(val: &SlotValue, state: &SessionState) -> String {
    match val {
        SlotValue::Text(s) | SlotValue::Enum(s) => {
            format_display_iso(s).unwrap_or_else(|| s.clone())
        }
        SlotValue::Bool(b) => if *b { "Yes" } else { "No" }.to_owned(),
        SlotValue::Handle(Handle::Entity(id)) => state
            .salience_ring
            .iter()
            .find(|e| e.entity_id == *id || e.handle == *id)
            .map_or_else(|| id.clone(), |e| e.title.clone()),
        SlotValue::Handle(Handle::Date(s)) => format_display_iso(s).unwrap_or_else(|| s.clone()),
        SlotValue::Handle(h) => h.as_str(),
        SlotValue::HandleList(list) => list
            .iter()
            .map(|h| match h {
                Handle::Entity(id) => state
                    .salience_ring
                    .iter()
                    .find(|e| e.entity_id == *id || e.handle == *id)
                    .map_or_else(|| id.clone(), |e| e.title.clone()),
                Handle::Date(s) => format_display_iso(s).unwrap_or_else(|| s.clone()),
                other => other.as_str(),
            })
            .collect::<Vec<_>>()
            .join(", "),
        SlotValue::Find(q) => format!("find({})", q.kind),
        SlotValue::Json(v) => v.to_string(),
    }
}

fn human_kind_label(kind: &str) -> &'static str {
    match kind {
        "task" => "Reminder",
        "list" | "task_list" => "List",
        "note" => "Note",
        "event" => "Event",
        "document" => "Document",
        "person" => "Person",
        "place" => "Place",
        "photo" => "Photo",
        "account" => "Account",
        "transaction" | "txn" => "Transaction",
        "category" => "Category",
        _ => "Item",
    }
}

fn ambiguous_prompt_and_options(
    step_idx: usize,
    field_name: &str,
    list_idx: Option<usize>,
    amb_handle: &str,
    kind: &str,
    ambiguous: &[AmbiguousGroup],
) -> (String, Vec<ProposalOption>) {
    let slot_key = match list_idx {
        Some(idx) => format!("{step_idx}:{field_name}[{idx}]"),
        None => format!("{step_idx}:{field_name}"),
    };
    if let Some(group) = ambiguous.iter().find(|a| a.handle == amb_handle) {
        let cands: Vec<_> = group
            .candidates
            .iter()
            .filter(|cand| !cand.deleted && reference_accepts(kind, field_name, &cand.kind))
            .collect();
        let opts = cands
            .iter()
            .map(|cand| {
                let duplicate_title = cands
                    .iter()
                    .filter(|other| other.title.eq_ignore_ascii_case(&cand.title))
                    .count()
                    > 1;
                let mixed_kinds = cands.iter().any(|other| other.kind != cand.kind);
                let label = if (duplicate_title || mixed_kinds) && !cand.kind.is_empty() {
                    format!("{} ({})", cand.title, human_kind_label(&cand.kind))
                } else {
                    cand.title.clone()
                };
                ProposalOption {
                    id: match list_idx {
                        Some(idx) => {
                            format!("resolve_{step_idx}_{field_name}_{idx}_{}", cand.entity_id)
                        }
                        None => format!("resolve_{step_idx}_{field_name}_{}", cand.entity_id),
                    },
                    label,
                    value: format!("{slot_key}=entity:{}", cand.entity_id),
                }
            })
            .collect();
        let uniform_kind = cands
            .first()
            .map(|c| c.kind.as_str())
            .filter(|k| !k.is_empty() && cands.iter().all(|o| o.kind == *k));
        let question = match uniform_kind {
            Some(k) => format!(
                "Which {} matching \"{}\" did you mean?",
                human_kind_label(k).to_ascii_lowercase(),
                group.surface
            ),
            None => format!("Which {} did you mean?", group.surface),
        };
        (question, opts)
    } else {
        (slot_prompt(kind, field_name).to_owned(), Vec::new())
    }
}

#[must_use]
pub fn reference_accepts(kind: &str, field: &str, candidate: &str) -> bool {
    if candidate.is_empty() {
        return true;
    }
    let op_kind = kind.split('.').next().unwrap_or(kind);
    let expected = match (op_kind, field) {
        ("task", "parent_id") => return matches!(candidate, "task" | "list" | "task_list"),
        ("task", "next_id") => "task",
        ("category", "parent_id") => "category",
        ("transaction" | "txn", "other_id") => return matches!(candidate, "transaction" | "txn"),
        ("person", "from" | "into") => "person",
        ("place", "from" | "into") => "place",
        ("workout", "with") => "person",
        _ => match field {
            "account_id" | "from_account_id" | "to_account_id" => "account",
            "category_id" => "category",
            "person_id" | "people" | "target" | "guests" | "related_id" => "person",
            "place_id" => "place",
            "note_id" => "note",
            "photo_id" => "photo",
            "calendar_id" => "calendar",
            "list_id" => "list",
            "notebook_id" => "notebook",
            "folder_id" => "folder",
            "album_id" => "album",
            "parent_id" => match op_kind {
                "note" => "notebook",
                "document" => "folder",
                "event" => "calendar",
                _ => return true,
            },
            "id" | "ids" if !matches!(op_kind, "entity" | "tag" | "flag") => match op_kind {
                k @ ("task" | "event" | "note" | "document" | "person" | "place" | "photo"
                | "album" | "account" | "transaction" | "txn" | "rule" | "workout") => k,
                _ => return true,
            },
            _ => return true,
        },
    };
    candidate == expected
        || matches!(
            (expected, candidate),
            ("transaction", "txn")
                | ("txn", "transaction")
                | ("list", "task_list")
                | ("task_list", "list")
        )
}
