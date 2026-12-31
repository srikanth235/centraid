use centraid_api_proto::core_v1 as wire;
use centraid_assist::exec::{Handle, SlotValue};
use centraid_assist::manifest::{FieldType, compiled_manifest};
use centraid_assist::state::{Proposal, ProposalField};
use centraid_domain::apps::{calendar, docs, money, notes, reminders};
use centraid_domain::read::Args;

use super::say::{self, Context};
use super::{Reads, change, facts};
use crate::words;

const NAMES: [&str; 4] = ["title", "name", "id", "ids"];

pub(in crate::assist) fn fields(
    reads: &mut impl Reads,
    cx: &Context,
    proposal: &Proposal,
) -> Vec<wire::AssistProposalField> {
    let mut out: Vec<_> = proposal
        .fields
        .iter()
        .filter(|field| field.missing || field.ambiguous)
        .map(|field| missing(reads, proposal, field))
        .collect();
    let [call] = proposal.calls.as_slice() else {
        return out;
    };
    if !change::adds(&call.op) {
        return out;
    }
    let Some(card) = compiled_manifest().action(&call.op) else {
        return out;
    };
    let owner = call.op.split('.').next().unwrap_or_default();
    let offered: &[&str] = match card.command.as_str() {
        "task.add" => &["due", "parent_id"],
        "transaction.add" => &["category_id"],
        _ => &[],
    };
    for field in &card.fields {
        let name = field.name.as_str();
        let key = format!("0:{name}");
        if NAMES.contains(&name) || out.iter().any(|shown| shown.name == key) {
            continue;
        }
        let value = call.slots.get(name);
        if value.is_none() && !offered.contains(&name) {
            continue;
        }
        let raw = value.and_then(text).unwrap_or_default();
        let kind = kind_of(&field.field_type);
        let said = match kind {
            _ if raw.is_empty() => empty(owner, name),
            wire::AssistFieldKind::Moment => say::opening(&change::day_of(cx, &raw)),
            wire::AssistFieldKind::Choice if name == "section_id" => call
                .slots
                .get("parent_id")
                .and_then(text)
                .and_then(|list| {
                    reads
                        .every(&reminders::SECTIONS, &Args::new().text("list_id", list))
                        .into_iter()
                        .find(|section| section.id == raw)
                })
                .map(|section| section.title)
                .unwrap_or_default(),
            wire::AssistFieldKind::Choice => facts::name_of(reads, &raw).unwrap_or_default(),
            _ if field.field_type == FieldType::Money => {
                let slot = |name: &str| call.slots.get(name).and_then(text);
                let code = slot("currency").or_else(|| {
                    reads
                        .rows(
                            &money::CURRENCY_OF,
                            &Args::new()
                                .text("account", slot("account_id").unwrap_or_default())
                                .text("id", slot("id").unwrap_or_default()),
                        )
                        .into_iter()
                        .next()
                        .map(|row| row.currency)
                });
                code.as_deref()
                    .and_then(|code| super::super::changes::decimal_text(&raw, code))
                    .unwrap_or_else(|| raw.clone())
            }
            _ => raw.clone(),
        };
        if said.is_empty() {
            continue;
        }
        let mut options = choices(reads, owner, name);
        for option in &mut options {
            option.chosen = option.value.strip_prefix("entity:").unwrap_or_default() == raw;
        }
        out.push(wire::AssistProposalField {
            name: key,
            label: label(owner, name),
            display_value: said,
            options,
            kind: kind.into(),
            value: raw,
            ..Default::default()
        });
    }
    out
}

fn missing(
    reads: &mut impl Reads,
    proposal: &Proposal,
    field: &ProposalField,
) -> wire::AssistProposalField {
    let own = format!("{}:{}", field.step_idx, field.name);
    let name = field
        .options
        .first()
        .and_then(|option| option.value.split_once('='))
        .map_or(own, |(name, _)| name.to_owned());
    let owner = proposal
        .calls
        .get(field.step_idx)
        .and_then(|call| call.op.split('.').next())
        .unwrap_or_default();
    let field_type = proposal
        .calls
        .get(field.step_idx)
        .and_then(|call| compiled_manifest().action(&call.op))
        .and_then(|card| card.fields.iter().find(|card| card.name == field.name))
        .map_or(FieldType::Text, |card| card.field_type.clone());
    let mut options: Vec<_> = field
        .options
        .iter()
        .map(|option| wire::AssistProposalOption {
            label: option.label.clone(),
            value: option
                .value
                .split_once('=')
                .map_or(option.value.as_str(), |(_, value)| value)
                .to_owned(),
            chosen: false,
        })
        .collect();
    if !field.ambiguous && field_type == FieldType::EntityRef {
        for choice in choices(reads, owner, &field.name) {
            if options.iter().all(|option| option.value != choice.value) {
                options.push(choice);
            }
        }
    }
    let kind = if field.ambiguous || !options.is_empty() {
        wire::AssistFieldKind::Choice
    } else {
        kind_of(&field_type)
    };
    wire::AssistProposalField {
        name,
        label: label(owner, &field.name),
        missing: true,
        ambiguous: field.ambiguous,
        question: field.question.clone(),
        options,
        kind: kind.into(),
        ..Default::default()
    }
}

fn kind_of(field: &FieldType) -> wire::AssistFieldKind {
    match field {
        FieldType::Date => wire::AssistFieldKind::Moment,
        FieldType::EntityRef => wire::AssistFieldKind::Choice,
        FieldType::Text | FieldType::Money | FieldType::Number => wire::AssistFieldKind::Words,
        _ => wire::AssistFieldKind::Unspecified,
    }
}

fn choices(reads: &mut impl Reads, owner: &str, name: &str) -> Vec<wire::AssistProposalOption> {
    let entity = |id: String, label: String| wire::AssistProposalOption {
        label,
        value: format!("entity:{id}"),
        chosen: false,
    };
    match name {
        "parent_id" if owner == "task" => {
            let mut lists = vec![wire::AssistProposalOption {
                label: words::reply_inbox().to_owned(),
                value: String::new(),
                chosen: false,
            }];
            lists.extend(
                reads
                    .rows(&reminders::LISTS, &Args::new())
                    .into_iter()
                    .map(|list| entity(list.id, list.title)),
            );
            lists
        }
        "account_id" => reads
            .rows(&money::ACCOUNTS, &Args::new())
            .into_iter()
            .map(|account| entity(account.id, account.title))
            .collect(),
        "category_id" | "parent_id" if name == "category_id" || owner == "category" => reads
            .every(&money::CATEGORIES, &Args::new())
            .into_iter()
            .map(|category| entity(category.id, category.title))
            .collect(),
        "parent_id" if owner == "note" => reads
            .rows(&notes::NOTEBOOKS, &Args::new())
            .into_iter()
            .map(|book| entity(book.id, book.title))
            .collect(),
        "parent_id" if owner == "document" => reads
            .rows(&docs::FOLDERS, &Args::new())
            .into_iter()
            .map(|folder| entity(folder.id, folder.title))
            .collect(),
        "parent_id" if owner == "event" => reads
            .rows(&calendar::CALENDARS, &Args::new())
            .into_iter()
            .map(|calendar| entity(calendar.id, calendar.title))
            .collect(),
        _ => Vec::new(),
    }
}

fn empty(owner: &str, name: &str) -> String {
    match name {
        "due" => words::reply_add_time(),
        "parent_id" if owner == "task" => words::reply_inbox(),
        "category_id" => words::reply_add_category(),
        _ => "",
    }
    .to_owned()
}

pub(super) fn label(owner: &str, name: &str) -> String {
    match name {
        "due" | "starts" | "posted_on" | "day" | "date" | "scheduled_on" => {
            words::reply_label_day()
        }
        "ends" => words::reply_label_ends(),
        "parent_id" if owner == "task" => words::reply_label_list(),
        "parent_id" if owner == "event" => words::reply_label_calendar(),
        "parent_id" | "section_id" => centraid_domain::action::field_label(owner, name),
        "account_id" => words::reply_label_account(),
        "category_id" => words::reply_label_category(),
        "location" | "location_name" | "place_id" => words::reply_label_place(),
        _ => {
            let plain = name.trim_end_matches("_id").replace('_', " ");
            return say::opening(&plain);
        }
    }
    .to_owned()
}

fn text(value: &SlotValue) -> Option<String> {
    match value {
        SlotValue::Text(text) | SlotValue::Enum(text) => Some(text.clone()),
        SlotValue::Handle(
            Handle::Date(text) | Handle::Money(text) | Handle::Number(text) | Handle::Entity(text),
        ) => Some(text.clone()),
        SlotValue::Json(serde_json::Value::String(text)) => Some(text.clone()),
        SlotValue::Json(value @ serde_json::Value::Number(_)) => Some(value.to_string()),
        _ => None,
    }
}
