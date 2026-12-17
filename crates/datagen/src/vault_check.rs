use std::collections::{BTreeMap, BTreeSet};

use centraid_assist::ir::{ActCall, Handle, IntentIr, QueryCall, SlotValue};
use centraid_assist::manifest::{CatalogManifest, FieldType};

/// Validates non-randomized catalog [`IntentIr`] against the compiled domain catalog without
/// reaching past the SQL confinement boundary (`crates/{ontology,vault,search,domain}`).
pub struct VaultSavepointValidator {
    actions: BTreeMap<String, BTreeSet<String>>,
    reads: BTreeSet<String>,
}

impl VaultSavepointValidator {
    /// Builds an in-memory validator indexed by compiled catalog actions, fields, and read kinds.
    ///
    /// # Errors
    /// Infallible for valid compiled manifests; returns `Result` for caller ergonomics.
    pub fn open(catalog: &CatalogManifest) -> Result<Self, String> {
        let mut actions = BTreeMap::new();
        for card in &catalog.actions {
            let fields: BTreeSet<String> = card.fields.iter().map(|f| f.name.clone()).collect();
            actions.insert(card.op.clone(), fields);
        }
        let reads = catalog.reads.iter().map(|r| r.kind.clone()).collect();
        Ok(Self { actions, reads })
    }

    /// Validates a non-randomized catalog [`IntentIr`] against compiled catalog actions, read
    /// kinds, guides, and field semantic types.
    ///
    /// # Errors
    /// Returns an error if any op, read kind, guide, slot name, or slot type violates the catalog.
    pub fn validate_savepoint(
        &self,
        ir: &IntentIr,
        catalog: &CatalogManifest,
    ) -> Result<(), String> {
        match ir {
            IntentIr::Do(calls) => {
                for call in calls {
                    self.stage_act_call(call, catalog)?;
                }
                Ok(())
            }
            IntentIr::Find(query) => self.validate_query(query, catalog),
            IntentIr::Calc(calc) => match &calc.source {
                centraid_assist::ir::CalcSource::Find(q) => self.validate_query(q, catalog),
                centraid_assist::ir::CalcSource::Set(_) => Ok(()),
            },
            IntentIr::Chat(chat) => match &chat.source {
                Some(centraid_assist::ir::ChatSource::Find(q)) => self.validate_query(q, catalog),
                _ => Ok(()),
            },
            IntentIr::Open(open) => {
                if catalog.guide(&open.id).is_none() {
                    return Err(format!("unknown guide id {}", open.id));
                }
                Ok(())
            }
            IntentIr::More { .. } | IntentIr::Math(_) | IntentIr::Undo | IntentIr::Cancel => Ok(()),
        }
    }

    fn stage_act_call(&self, call: &ActCall, catalog: &CatalogManifest) -> Result<(), String> {
        let Some(allowed_fields) = self.actions.get(&call.op) else {
            return Err(format!("unknown catalog action {}", call.op));
        };
        let card = catalog
            .action(&call.op)
            .ok_or_else(|| format!("unknown catalog action {}", call.op))?;

        for (slot_name, slot_val) in &call.slots {
            if !allowed_fields.contains(slot_name) {
                return Err(format!("unknown slot {}.{}", card.op, slot_name));
            }
            let field = card
                .fields
                .iter()
                .find(|f| f.name == *slot_name)
                .ok_or_else(|| format!("unknown slot {}.{}", card.op, slot_name))?;

            if let SlotValue::Find(nested) = slot_val {
                self.validate_query(nested, catalog)?;
            }
            validate_slot_type(&card.op, slot_name, &field.field_type, slot_val)?;
        }
        Ok(())
    }

    fn validate_query(&self, query: &QueryCall, catalog: &CatalogManifest) -> Result<(), String> {
        if !self.reads.contains(&query.kind) {
            return Err(format!("unknown catalog read kind {}", query.kind));
        }
        let Some(card) = catalog.read(&query.kind) else {
            return Err(format!("missing ReadCard for {}", query.kind));
        };
        for (filter_name, filter_val) in &query.filters {
            let field = card
                .fields
                .iter()
                .find(|f| f.name == *filter_name)
                .ok_or_else(|| format!("unknown filter {}.{}", card.kind, filter_name))?;
            validate_slot_type(&card.kind, filter_name, &field.field_type, filter_val)?;
        }
        Ok(())
    }
}

fn validate_slot_type(
    op: &str,
    name: &str,
    expected: &FieldType,
    actual: &SlotValue,
) -> Result<(), String> {
    let ok = match expected {
        FieldType::Money => matches!(actual, SlotValue::Handle(Handle::Money(_))),
        FieldType::Number => matches!(actual, SlotValue::Handle(Handle::Number(_))),
        FieldType::Date => match actual {
            SlotValue::Handle(Handle::Date(_)) => true,
            SlotValue::HandleList(list)
                if op == "daily_figure" && name == "day" && !list.is_empty() =>
            {
                list.iter().all(|h| matches!(h, Handle::Date(_)))
            }
            _ => false,
        },
        FieldType::Phone => matches!(actual, SlotValue::Handle(Handle::Phone(_))),
        FieldType::Email => matches!(actual, SlotValue::Handle(Handle::Email(_))),
        FieldType::ContactValue => matches!(
            actual,
            SlotValue::Text(_)
                | SlotValue::Handle(Handle::Phone(_) | Handle::Email(_) | Handle::Reply(_))
        ),
        FieldType::Bool => matches!(actual, SlotValue::Bool(_)),
        FieldType::Text => matches!(
            actual,
            SlotValue::Text(_) | SlotValue::Handle(Handle::Reply(_))
        ),
        FieldType::Enum(values) => {
            matches!(actual, SlotValue::Enum(v) if values.iter().any(|allowed| allowed == v))
        }
        FieldType::EntityRef => match actual {
            SlotValue::Handle(
                Handle::Entity(_) | Handle::Ambiguous(_) | Handle::ChainRef(_) | Handle::Set(_),
            ) => true,
            SlotValue::HandleList(list) => list.iter().all(|h| {
                matches!(
                    h,
                    Handle::Entity(_) | Handle::Ambiguous(_) | Handle::ChainRef(_)
                )
            }),
            SlotValue::Find(_) => true,
            _ => false,
        },
        FieldType::Set => matches!(
            actual,
            SlotValue::Handle(Handle::Set(_)) | SlotValue::Find(_)
        ),
    };
    if ok {
        Ok(())
    } else {
        Err(format!(
            "slot {op}.{name} expected {expected:?}, got {actual:?}"
        ))
    }
}
