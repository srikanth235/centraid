//! One atomic, source-keyed import of a bank statement.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::OptionalExtension;
use serde::Deserialize;
use serde_json::{Value as Json, json};

use crate::commands::money;
use crate::commands::{CommandCondition, CommandCtx, CommandDefinition, Idempotency};
use crate::error::{Result, VaultError};

const MAX_ROWS: usize = super::IMPORT_ROWS;
const MAX_AMOUNT: i64 = super::MAX_AMOUNT_MINOR;

#[derive(Deserialize)]
struct Input {
    account_id: String,
    rows: Vec<InputRow>,
    #[serde(default)]
    layout: Option<super::SavedProfile>,
    #[serde(default)]
    checkpoint: Option<CheckpointInput>,
}

#[derive(Deserialize)]
struct CheckpointInput {
    as_of: String,
    balance: String,
}

#[derive(Deserialize)]
struct InputRow {
    external_id: String,
    posted_on: String,
    value_date: Option<String>,
    amount: String,
    flow: money::Flow,
    description: String,
    display_name: Option<String>,
    memo: Option<String>,
    check_number: Option<String>,
    bank_type: Option<String>,
    source: String,
    status: Option<String>,
    original_amount: Option<String>,
    original_currency: Option<String>,
}

impl InputRow {
    fn original(&self) -> Result<Option<i64>> {
        self.original_amount
            .as_deref()
            .zip(self.original_currency.as_deref())
            .map(|(raw, code)| self.flow.amount(raw, code))
            .transpose()
    }
}

fn pre_import(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let input: Input = ctx.parse_input()?;
    let connection = ctx.connection();
    let live: bool = match crate::id::try_parse_id_bytes(&input.account_id) {
        Some(account_bytes) => connection.query_row(
            "SELECT EXISTS (SELECT 1 FROM account a JOIN entity e ON e.id = a.id
                             WHERE a.id = ?1 AND e.deleted_at IS NULL)",
            [account_bytes],
            |row| row.get(0),
        )?,
        None => false,
    };
    if !live {
        return Ok(Some("That account is no longer here.".to_owned()));
    }
    if input.rows.is_empty() {
        return Ok(Some("Couldn’t read any rows in this statement.".to_owned()));
    }
    if input.layout.is_some() && input.rows.iter().any(|row| row.source != "csv") {
        return Ok(Some(
            "A saved column layout belongs to a CSV statement.".to_owned(),
        ));
    }
    if input
        .layout
        .as_ref()
        .is_some_and(|layout| !layout.is_valid())
    {
        return Ok(Some(
            "Couldn’t use the saved columns. Choose them again.".to_owned(),
        ));
    }
    if input.checkpoint.is_some() && input.rows.iter().any(|row| row.source != "ofx") {
        return Ok(Some(
            "A closing balance belongs to an OFX statement.".to_owned(),
        ));
    }
    let currency = money::account_currency(connection, &input.account_id)?;
    if let Some(checkpoint) = &input.checkpoint
        && (money::signed(&checkpoint.balance, &currency)?.unsigned_abs() > MAX_AMOUNT as u64
            || !crate::commands::money::is_day(connection, &checkpoint.as_of)?)
    {
        return Ok(Some(
            "Couldn’t read the statement’s closing balance.".to_owned(),
        ));
    }
    if input.rows.len() > MAX_ROWS {
        return Ok(Some(format!(
            "A statement can have at most {MAX_ROWS} rows."
        )));
    }
    let mut keys = BTreeSet::new();
    for (at, row) in input.rows.iter().enumerate() {
        let number = at + 1;
        if row.external_id.is_empty() || row.external_id.trim() != row.external_id {
            return Ok(Some(format!(
                "Couldn’t read row {number} of this statement."
            )));
        }
        if !keys.insert(&row.external_id) {
            return Ok(Some(format!(
                "Row {number} appears twice in this statement."
            )));
        }
        let Some(day) =
            super::date::resolve(super::date::shape(&row.posted_on), super::DateOrder::Ymd)
        else {
            return Ok(Some(format!("Couldn’t read the date in row {number}.")));
        };
        if !crate::commands::money::is_day(connection, &day)? {
            return Ok(Some(format!("Couldn’t read the date in row {number}.")));
        }
        if let Some(value_date) = row.value_date.as_deref()
            && !crate::commands::money::is_day(connection, value_date)?
        {
            return Ok(Some(format!(
                "Couldn’t read the value date in row {number}."
            )));
        }
        let amount = row.flow.amount(&row.amount, &currency)?;
        if amount == 0 || amount.unsigned_abs() > MAX_AMOUNT as u64 {
            return Ok(Some(format!("Couldn’t read the amount in row {number}.")));
        }
        let title = row.display_name.as_deref().unwrap_or(&row.description);
        if title.chars().count() > 200 || row.description.chars().count() > 2_000 {
            return Ok(Some(format!("Row {number} has text that’s too long.")));
        }
        if row
            .memo
            .as_ref()
            .is_some_and(|text| text.chars().count() > 2_000)
            || row
                .check_number
                .as_ref()
                .is_some_and(|text| text.chars().count() > 200)
            || row
                .bank_type
                .as_ref()
                .is_some_and(|text| text.chars().count() > 200)
        {
            return Ok(Some(format!("Row {number} has text that’s too long.")));
        }
        if !matches!(row.source.as_str(), "csv" | "ofx") {
            return Ok(Some(format!(
                "Couldn’t read row {number} of this statement."
            )));
        }
        if row
            .status
            .as_deref()
            .is_some_and(|status| !crate::lookups::TXN_INPUT_STATUS.contains(&status))
        {
            return Ok(Some(format!(
                "Couldn’t read row {number} of this statement."
            )));
        }
        if row.original_amount.is_some() != row.original_currency.is_some() {
            return Ok(Some(format!(
                "Row {number} is missing part of its original amount."
            )));
        }
        if row
            .original()?
            .is_some_and(|amount| amount.unsigned_abs() > MAX_AMOUNT as u64)
            || row.original_currency.as_deref().is_some_and(|currency| {
                currency.len() != 3 || !currency.bytes().all(|byte| byte.is_ascii_uppercase())
            })
        {
            return Ok(Some(format!(
                "Couldn’t read the original amount in row {number}."
            )));
        }
    }
    Ok(None)
}

fn import(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let input: Input = ctx.parse_input()?;
    let connection = ctx.connection();
    let currency = money::account_currency(connection, &input.account_id)?;
    let records: Vec<Json> = input
        .rows
        .iter()
        .map(|row| {
            let title = row.display_name.as_deref().unwrap_or(&row.description);
            let check_number = row
                .check_number
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            Ok(json!({
                "external_id": row.external_id,
                "fields": {
                    "title": title,
                    "posted_on": row.posted_on,
                    "value_date": row.value_date,
                    "amount_minor": row.flow.amount(&row.amount, &currency)?,
                    "status": row.status.as_deref().unwrap_or("posted"),
                    "original_amount_minor": row.original()?,
                    "original_currency": row.original_currency,
                    "check_number": check_number,
                    "line": {
                        "source": row.source,
                        "description": row.description,
                        "memo": row.memo,
                        "check_number": row.check_number,
                        "bank_type": row.bank_type
                    }
                }
            }))
        })
        .collect::<Result<_>>()?;
    let tallies = crate::commands::follow::import_statement(ctx, &input.account_id, &records)?;
    let origin_id = tallies
        .get("origin")
        .and_then(Json::as_str)
        .ok_or_else(|| VaultError::Invariant {
            context: "the statement merge returned no origin".to_owned(),
        })?;
    let origin_bytes = crate::id::parse_id_bytes(origin_id)?;
    let account_bytes = crate::id::parse_id_bytes(&input.account_id)?;
    let mut statement_layouts = Vec::new();
    if let Some(layout) = input.layout {
        let stored: Option<String> = connection.query_row(
            "SELECT config FROM origin WHERE id = ?1",
            [origin_bytes],
            |row| row.get(0),
        )?;
        let restore_layout = if let Some(config) = stored.as_deref() {
            let mut value: Json =
                serde_json::from_str(config).map_err(|_| VaultError::Invariant {
                    context: "a statement import profile is not valid JSON".to_owned(),
                })?;
            if let Some(object) = value.as_object_mut() {
                object.remove("v");
            }
            value
        } else {
            Json::Null
        };
        let expected_layout = serde_json::to_value(&layout).map_err(|_| VaultError::Invariant {
            context: "a statement import profile could not be encoded".to_owned(),
        })?;
        if restore_layout != expected_layout {
            let mut saved = expected_layout.clone();
            if let Some(object) = saved.as_object_mut() {
                object.insert("v".to_owned(), json!(1));
            }
            connection.execute(
                "UPDATE origin SET config = ?2 WHERE id = ?1",
                rusqlite::params![origin_bytes, saved.to_string()],
            )?;
            statement_layouts.push(json!({
                "account_id": input.account_id,
                "expected_layout": expected_layout,
                "restore_layout": restore_layout
            }));
        }
    }
    let mut checkpoints = Vec::new();
    if let Some(checkpoint) = input.checkpoint {
        let balance = money::signed(&checkpoint.balance, &currency)?;
        let previous: Option<i64> = connection
            .query_row(
                "SELECT balance_minor FROM checkpoint WHERE account_id = ?1 AND day = ?2",
                rusqlite::params![account_bytes, checkpoint.as_of],
                |row| row.get(0),
            )
            .optional()?;
        if previous != Some(balance) {
            connection.execute(
                "INSERT INTO checkpoint(account_id, day, balance_minor) VALUES (?1, ?2, ?3)
                 ON CONFLICT(account_id, day) DO UPDATE SET balance_minor = excluded.balance_minor",
                rusqlite::params![account_bytes, checkpoint.as_of, balance],
            )?;
            checkpoints.push(json!({
                "account_id": input.account_id,
                "day": checkpoint.as_of,
                "expected_balance": money::decimal(balance, &currency),
                "restore_balance": previous.map(|v| money::decimal(v, &currency))
            }));
        }
    }
    let created_targets: BTreeSet<String> = tallies
        .get("added_ids")
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
        .filter_map(Json::as_str)
        .map(str::to_owned)
        .collect();
    let updated_targets: BTreeSet<String> = tallies
        .get("updated_ids")
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
        .filter_map(Json::as_str)
        .map(str::to_owned)
        .collect();
    let mut created_ids = Vec::new();
    let mut created_items = Vec::new();
    let mut emitted_created = BTreeSet::new();
    let mut updated_by_id = BTreeMap::<String, i64>::new();
    for row in &input.rows {
        let entity_id: Option<String> = connection.query_row(
            "SELECT entity_id FROM source WHERE origin_id = ?1 AND external_id = ?2
               AND ifnull(device_id, '') = ''",
            rusqlite::params![origin_bytes, row.external_id],
            |row| crate::id::get_opt_id(row, 0),
        )?;
        let Some(id) = entity_id else { continue };
        if created_targets.contains(&id) {
            if emitted_created.insert(id.clone()) {
                created_ids.push(id.clone());
                created_items.push(json!({
                    "id": id,
                    "expected_rev": crate::history::edit_version(connection, &id)?
                }));
            }
        } else if updated_targets.contains(&id) {
            let old_head = crate::history::edit_version(connection, &id)?;
            updated_by_id.insert(id, old_head.saturating_add(1));
        }
    }
    let updated_items: Vec<Json> = updated_by_id
        .into_iter()
        .map(|(id, seq)| json!({ "id": id, "seq": seq, "expected_rev": seq }))
        .collect();
    let mut result = tallies;
    let object = result
        .as_object_mut()
        .ok_or_else(|| VaultError::Invariant {
            context: "the statement merge returned a non-object".to_owned(),
        })?;
    object.insert("created_ids".to_owned(), json!(created_ids));
    object.insert("created_items".to_owned(), json!(created_items));
    object.insert("updated_items".to_owned(), json!(updated_items));
    object.insert("statement_layouts".to_owned(), json!(statement_layouts));
    object.insert("checkpoints".to_owned(), json!(checkpoints));
    Ok(result)
}

pub fn definitions() -> Vec<CommandDefinition> {
    vec![CommandDefinition::plain(
        "transaction.import",
        "transaction",
        status_schema!(
            r#"{
          "type": "object",
          "required": ["account_id", "rows"],
          "additionalProperties": false,
          "properties": {
            "account_id": {"type":"string", "minLength":1},
            "rows": {"type":"array", "minItems":1, "maxItems":20000,
              "items": {
                "type":"object", "required":["external_id","posted_on","amount","flow","description","source"],
                "additionalProperties":false,
                "properties": {
                  "external_id":{"type":"string", "minLength":1, "maxLength":200},
                  "posted_on":{"type":"string", "minLength":1, "maxLength":10},
                  "value_date":{"type":["string","null"], "pattern":"^[0-9]{4}-[0-9]{2}-[0-9]{2}$"},
                  "amount":{"type":"string","minLength":1},
                  "flow":{"type":"string","enum":["in","out"]},
                  "description":{"type":"string", "maxLength":8000},
                  "display_name":{"type":["string","null"], "maxLength":1000},
                  "memo":{"type":["string","null"], "maxLength":8000},
                  "check_number":{"type":["string","null"], "maxLength":1000},
                  "bank_type":{"type":["string","null"], "maxLength":1000},
                  "source":{"type":"string", "enum":["csv","ofx"]},
                  "status":{"type":["string","null"], "enum":"#,
            crate::lookups::TXN_INPUT_STATUS
                .map(Some)
                .into_iter()
                .chain([None])
                .collect::<Vec<_>>(),
            concat!(
                r#"},
                  "original_amount":{"type":["string","null"],"minLength":1},
                  "original_currency":{"type":["string","null"], "maxLength":3}
                }
              }
            },
            "layout": "#,
                crate::commands::txn_import::layout_schema!(),
                r#",
            "checkpoint": {
              "type": ["object", "null"],
              "required": ["as_of", "balance"],
              "additionalProperties": false,
              "properties": {
                "as_of": { "type": "string", "pattern": "^[0-9]{4}-[0-9]{2}-[0-9]{2}$" },
                "balance": { "type": "string", "minLength": 1 }
              }
            }
          }
        }"#
            )
        ),
        Idempotency::Idempotent,
        &[CommandCondition {
            predicate: "the statement and every row are valid before mutation",
            check: |ctx| money::checked(pre_import(ctx)),
        }],
        import,
    )]
}

#[cfg(test)]
mod tests {
    use serde_json::{Value as Json, json};

    #[test]
    fn statement_layouts_validate_identically_for_import_remember_and_restore() {
        let registry = crate::commands::Registry::with_system_commands().unwrap();
        let valid = json!({
            "header_fingerprint":"sample", "delimiter":",", "date_order":"dmy",
            "sign_mode":"signed", "date_col":0, "desc_col":1, "amount_col":2,
        });
        let mut invalid = valid.clone();
        invalid["amount_col"] = json!(-1);
        for (layout, accepted) in [(valid, true), (Json::Null, true), (invalid, false)] {
            for (name, input) in [
                (
                    "transaction.import",
                    json!({"account_id":"a", "layout":layout, "rows":[{
                        "external_id":"x", "posted_on":"2026-01-01", "amount":"1.00", "flow":"in",
                        "description":"test", "source":"csv"
                    }]}),
                ),
                (
                    "account.remember_layout",
                    json!({"id":"a", "layout":layout}),
                ),
                (
                    "history.restore_many",
                    json!({"statement_layouts":[{
                        "account_id":"a", "expected_layout":layout, "restore_layout":layout
                    }]}),
                ),
            ] {
                let schema = registry.get(name).unwrap().schema();
                assert_eq!(
                    jsonschema::is_valid(schema, &input),
                    accepted,
                    "{name} {layout}"
                );
            }
        }
    }
}
