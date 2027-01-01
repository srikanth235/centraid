use std::sync::OnceLock;

pub use crate::action::ArgumentRule;
use crate::action::{ActionDecl, ChatInput, Field, Planner, SemanticType};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WriteField {
    pub name: &'static str,
    pub ty: SemanticType,
    pub unit: Option<&'static str>,
    pub required: bool,
    pub accepts_interval: bool,
}

#[derive(Debug)]
pub struct WriteAction {
    pub op: String,
    pub decl: &'static ActionDecl,
    pub fields: Vec<WriteField>,
}

#[must_use]
pub fn argument_rule(op: &str) -> ArgumentRule {
    write_action(op).map_or(ArgumentRule::Required, |action| action.decl.arguments)
}

#[must_use]
pub fn writes() -> &'static [WriteAction] {
    static WRITES: OnceLock<Vec<WriteAction>> = OnceLock::new();
    WRITES.get_or_init(|| {
        crate::ACTIONS
            .iter()
            .filter(|decl| decl.planner == Planner::Write)
            .map(|decl| {
                let mut fields: Vec<_> = decl
                    .input
                    .iter()
                    .filter(|f| {
                        !f.minted
                            && !f.screen
                            && !decl.chat_fixed.iter().any(|(key, _)| *key == f.name)
                    })
                    .filter_map(write_slot)
                    .collect();
                fields.sort_by_key(|f| (!f.required, field_priority_rank(f.name), f.name));
                WriteAction {
                    op: decl.name(),
                    decl,
                    fields,
                }
            })
            .collect()
    })
}

fn write_action(op: &str) -> Option<&'static WriteAction> {
    writes().iter().find(|action| action.op == op)
}

#[must_use]
pub fn write_fields(op: &str) -> &'static [WriteField] {
    write_action(op).map_or(&[], |action| &action.fields)
}

#[must_use]
pub fn write_field(op: &str, name: &str) -> Option<&'static WriteField> {
    write_fields(op).iter().find(|field| field.name == name)
}

fn write_slot(field: &Field) -> Option<WriteField> {
    let required = match field.chat? {
        ChatInput::Argument => field.required,
        ChatInput::Ask => true,
        ChatInput::Defaulted => false,
        ChatInput::Precondition
        | ChatInput::Provenance
        | ChatInput::Selection
        | ChatInput::AppOnly => return None,
    };
    Some(WriteField {
        name: field.name,
        ty: field.semantic?,
        unit: field.unit,
        accepts_interval: field.accepts_interval,
        required,
    })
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

#[must_use]
pub fn accepts_interval(op: &str, field: &str) -> bool {
    write_field(op, field).is_some_and(|input| input.accepts_interval)
}
