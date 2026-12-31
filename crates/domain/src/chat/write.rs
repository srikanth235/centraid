use std::collections::BTreeSet;
use std::sync::OnceLock;

use crate::action::{ActionDecl, Chat, Field, Handoff, Planner, SemanticType, semantic_type};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WriteField {
    pub name: &'static str,
    pub ty: SemanticType,
    pub unit: Option<&'static str>,
    pub required: bool,
}

#[derive(Debug)]
pub struct WriteAction {
    pub op: String,
    pub decl: &'static ActionDecl,
    pub fields: Vec<WriteField>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArgumentRule {
    Required,
    Standalone(&'static str),
    AtLeastOne(&'static [&'static str]),
}

#[must_use]
pub fn argument_rule(op: &str) -> ArgumentRule {
    match op {
        "task.add" => ArgumentRule::Standalone("due"),
        "budget.set" => ArgumentRule::AtLeastOne(&["amount", "carry"]),
        _ => ArgumentRule::Required,
    }
}

#[must_use]
pub fn writes() -> &'static [WriteAction] {
    static WRITES: OnceLock<Vec<WriteAction>> = OnceLock::new();
    WRITES.get_or_init(|| {
        let mut seen = BTreeSet::new();
        let mut actions = Vec::new();
        for decl in crate::ACTIONS {
            let op = decl.name();
            if decl.planner != Planner::Write
                || !is_chat_reachable_action(decl, &op)
                || !seen.insert(op.clone())
            {
                continue;
            }
            let mut fields = action_fields(decl, &op);
            fields.sort_by_key(|f| (!f.required, field_priority_rank(f.name), f.name));
            actions.push(WriteAction { op, decl, fields });
        }
        actions
    })
}

#[must_use]
pub fn write_fields(op: &str) -> &'static [WriteField] {
    writes()
        .iter()
        .find(|action| action.op == op)
        .map_or(&[], |action| &action.fields)
}

#[must_use]
pub fn write_field(op: &str, name: &str) -> Option<&'static WriteField> {
    write_fields(op).iter().find(|field| field.name == name)
}

fn action_fields(decl: &ActionDecl, op: &str) -> Vec<WriteField> {
    let has_id = decl.input.iter().any(|f| !f.minted && f.name == "id");
    let has_ids = decl.input.iter().any(|f| !f.minted && f.name == "ids");
    decl.input
        .iter()
        .filter(|f| {
            !f.minted
                && !f.screen
                && !decl.chat_fixed.iter().any(|(key, _)| *key == f.name)
                && !matches!(f.name, "expected_rev" | "expected_owed" | "sealed")
                && (f.required || !is_chat_hidden_field(f.name, has_id))
                && exposed(op, f.name)
        })
        .map(|f| {
            let required = match (op, f.name) {
                ("person.add_note" | "transaction.add", "title")
                | ("measurement.add" | "measurement.clear", "metric")
                | ("rule.add", "category_id") => true,
                ("transaction.add", "account_id" | "posted_on")
                | ("checkpoint.add", "day")
                | ("reading.add", "at") => false,
                (_, "id") if has_ids => true,
                _ => f.required,
            };
            write_slot(decl, f, required)
        })
        .collect()
}

fn exposed(op: &str, key: &str) -> bool {
    match op {
        "entity.empty_trash" => key == "kind",
        "task.reopen" => key == "id",
        "touch.edit" => key != "append",
        "note.add" => !matches!(key, "format" | "properties"),
        "note.edit" => !matches!(key, "body" | "format" | "properties"),
        "person.add" | "person.edit" => {
            !matches!(key, "form" | "prefix" | "suffix" | "middle" | "list_id")
        }
        "person.save_contact_point" => key != "point_id",
        "person.add_note" => key != "note_id",
        "event.add_guest" => !matches!(key, "role" | "status" | "organizer"),
        "measurement.add" | "measurement.clear" => !matches!(key, "id" | "person_id"),
        "reading.add" => matches!(key, "at" | "metric" | "value"),
        "rule.add" | "rule.edit" => {
            !matches!(key, "action_json" | "scope" | "min" | "max")
                && (op == "rule.edit" || key != "enabled")
        }
        "task.add" | "task.edit" => !matches!(key, "done_at" | "scheduled_on"),
        "transaction.add" | "transaction.edit" => !matches!(key, "splits" | "status"),
        _ => true,
    }
}

fn write_slot(decl: &ActionDecl, field: &Field, required: bool) -> WriteField {
    use SemanticType::{Email, EntityRef, Enum, Money, Number, Text};
    let input = field.name;
    let ty = match (decl.command, input) {
        ("entity.empty_trash", "kind") => Enum(&[
            "task",
            "note",
            "document",
            "photo",
            "person",
            "transaction",
            "account",
        ]),
        ("person.add_date", "kind") => Enum(&centraid_vault::lookups::PersonDateKind::CODES),
        ("person.save_contact_point", "kind") => {
            Enum(&["phone", "email", "address", "url", "handle", "social", "im"])
        }
        ("task.add" | "task.edit", "priority") => Enum(&["high", "medium", "low", "none"]),
        ("account.add" | "account.edit", "type") => {
            Enum(&centraid_vault::lookups::AccountType::CODES)
        }
        ("person.merge" | "place.merge", "into") => EntityRef,
        ("event.add_guest" | "event.respond", "address") => Email,
        ("workout.add" | "workout.edit", "moving_s" | "distance_m") => Number,
        ("transaction.split", "splits") => Text,
        ("measurement.add" | "measurement.clear", "metric") => {
            Enum(&centraid_vault::lookups::DAILY_HEALTH_METRICS)
        }
        ("reading.add", "metric") => Enum(&["weight_kg"]),
        ("reading.add", "at") => SemanticType::DateTime,
        ("note.append" | "note.remove_item" | "note.toggle_item", "items") => SemanticType::SetRef,
        _ => match semantic_type(decl, field) {
            Text if !super::enum_cues_for(decl.kind, input).is_empty() => {
                Enum(super::model::enum_values(decl.kind, input))
            }
            other => other,
        },
    };
    let unit = if ty == Money {
        Some("major")
    } else {
        match input {
            "moving_s" => Some("s"),
            "travel_min" => Some("min"),
            "distance_m" | "climb_m" => Some("m"),
            "heart_bpm" => Some("bpm"),
            "energy_kcal" => Some("kcal"),
            "cadence_days" => Some("days"),
            _ => None,
        }
    };
    WriteField {
        name: field.name,
        ty,
        unit,
        required,
    }
}

#[must_use]
pub fn field_priority_rank(name: &str) -> u8 {
    match name {
        "id" | "device_id" | "sub_id" | "vehicle_id" | "pet_id" | "plant_id" | "book_id"
        | "category_id" | "date_id" | "point_id" | "from" | "people" => 0,
        "into" | "person_id" | "account_id" | "other_id" | "photo_id" | "ids" => 1,
        "title" | "kind" | "service" | "med" | "care" | "mode" | "cycle" | "metric" | "type"
        | "name" | "label" | "match_mode" | "scope" => 2,
        "flow" => 4,
        "amount" | "balance" | "opening" | "value" | "cost" | "pages" | "distance_m"
        | "moving_s" | "mileage" | "fee" | "percent" | "energy_kcal" | "climb_m" | "heart_bpm" => 3,
        "starts" | "due" | "posted_on" | "day" | "month" | "on" | "given_on" | "date"
        | "taken_at" | "expires_on" | "journal_on" | "opening_on" | "ends" => 4,
        "body" | "body_text" | "items" | "text" | "match_text" | "rule" | "priority" | "status"
        | "description" | "notes" | "memo" | "preferred" | "role" => 5,
        _ => 6,
    }
}

fn is_chat_reachable_action(decl: &ActionDecl, op: &str) -> bool {
    const ACTIVE_IN_CHAT_OPEN_EXCEPTIONS: &[&str] = &[
        "transaction.link_transfer",
        "place.add",
        "place.edit",
        "person.add_date",
        "person.add_relationship",
        "person.save_contact_point",
        "touch.edit",
    ];
    match decl.chat {
        Chat::Handoff(Handoff::PickFile | Handoff::OwnerCheck | Handoff::Reveal) => return false,
        Chat::Handoff(Handoff::Open) if !ACTIVE_IN_CHAT_OPEN_EXCEPTIONS.contains(&op) => {
            return false;
        }
        _ => {}
    }
    // Locker secrets stay confined behind guide routes; internal graph/import/export ops stay out of chat tools.
    if matches!(
        decl.kind,
        "locker" | "locker_item" | "edge" | "link" | "follow" | "history" | "concept"
    ) {
        return false;
    }
    if decl.verb.starts_with("import")
        || decl.verb.starts_with("export")
        || decl.verb.starts_with("asset_")
        || decl.verb.starts_with("reorder_")
        || matches!(
            decl.verb,
            "restore_version"
                | "confirm_match"
                | "dismiss_match"
                | "reconsider_match"
                | "mark_gone"
                | "keep_here"
                | "set_avatar"
                | "organize"
                | "edit_occurrence"
        )
    {
        return false;
    }
    !matches!(
        op,
        "photo.add"
            | "document.replace"
            | "person.save"
            | "event.add/ics"
            | "event.split"
            | "account.edit/currency"
            | "task.edit/reschedule"
            | "person.edit/cadence"
    )
}

fn is_chat_hidden_field(name: &str, has_id_slot: bool) -> bool {
    if name == "ids" && has_id_slot {
        return true;
    }
    matches!(
        name,
        "expected_rev"
            | "expected_current"
            | "arrived_label"
            | "arrived_via"
            | "lat"
            | "lon"
            | "location_lat"
            | "location_lon"
            | "location_proximity"
            | "location_radius_m"
            | "preserve_exact"
            | "original_amount"
            | "original_currency"
            | "value_date"
            | "phonetic"
            | "sort_name"
            | "external_ref"
            | "check_number"
            | "attachments"
            | "availability"
            | "busy"
            | "timing"
            | "zone"
            | "offset_min"
            | "recorded_by"
            | "edit_params"
            | "edited_from"
            | "anchor"
            | "position"
            | "reminders"
            | "defer_collect"
            | "limit"
    )
}

#[must_use]
pub fn accepts_interval(op: &str, field: &str) -> bool {
    matches!(
        (op, field),
        ("task.edit", "due") | ("event.edit", "starts" | "ends") | ("event.add", "ends")
    )
}
