//! Faithful projections for Money writes whose complete visible state is in `World`.
//!
//! Transaction creation, filing, visible line edits, and exact split replacement are projected
//! from the bounded ledger in World. Rule changes use the exact pattern and category facts
//! projected with each rule. Applying rules across the ledger remains unsupported because World
//! does not carry every matching transaction.

use serde_json::{Value, json};

use crate::native::door::Ran;
use crate::native::meta::Kind;
use crate::native::world::{Row, Val, World};

fn ok(output: Value) -> Ran {
    Ran {
        ok: true,
        output,
        reason: None,
        predicate: None,
        inverse: None,
    }
}

fn text<'a>(input: &'a Value, key: &str) -> Result<&'a str, String> {
    input
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("error: Money projection requires text field {key}"))
}

fn bool(input: &Value, key: &str) -> Result<bool, String> {
    input
        .get(key)
        .and_then(Value::as_bool)
        .ok_or_else(|| format!("error: Money projection requires boolean field {key}"))
}

fn only(input: &Value, allowed: &[&str], command: &str) -> Result<(), String> {
    let object = input
        .as_object()
        .ok_or_else(|| format!("error: {command} input is not an object"))?;
    if let Some(key) = object.keys().find(|key| !allowed.contains(&key.as_str())) {
        return Err(format!(
            "error: {command} field `{key}` is not represented in World"
        ));
    }
    Ok(())
}

/// Apply a Money command only when World contains every fact needed to reproduce its readback.
pub(crate) fn apply(
    world: &mut World,
    now: &str,
    command: &str,
    input: &Value,
) -> Result<Ran, String> {
    match command {
        "account.set_opening" => set_opening(world, input),
        "budget.set" => set_budget(world, input),
        "budget.set_carry" => set_carry(world, input),
        "category.add" => add_category(world, now, input),
        "txn.add" => add_transaction(world, now, input),
        "txn.categorize" => categorize_transactions(world, now, input),
        "txn.edit" => edit_transaction(world, now, input),
        "rule.add" => add_rule(world, now, input),
        "rule.edit" => edit_rule(world, now, input),
        "rule.delete" => delete_rule(world, input),
        "txn.split" => split_transaction(world, input),
        "rule.apply" => Err(format!(
            "error: park_money cannot faithfully project {command} from the current World fields"
        )),
        other => Err(format!("error: park_money has no patch for {other}")),
    }
}

fn category_name(world: &World, id: &str) -> Result<String, String> {
    world
        .rows
        .get(&(Kind::Category, id.to_owned()))
        .filter(|row| !row.trashed)
        .map(|row| row.name.clone())
        .ok_or_else(|| format!("error: category {id} is outside the bounded World"))
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct ProjectedSplit {
    position: String,
    category_id: String,
    amount_minor: i64,
    memo: Option<String>,
}

fn transaction_splits(row: &Row, id: &str) -> Result<Vec<ProjectedSplit>, String> {
    if row.extra.get("txn_splits_complete").map(String::as_str) != Some("true") {
        return Err(format!(
            "error: transaction {id} split parts are incomplete in World"
        ));
    }
    let split_count = row
        .extra
        .get("txn_split_count")
        .and_then(|value| value.parse::<usize>().ok())
        .filter(|count| *count <= 50)
        .ok_or_else(|| format!("error: transaction {id} lacks bounded split metadata"))?;
    let raw = row
        .extra
        .get("txn_splits_json")
        .ok_or_else(|| format!("error: transaction {id} lacks complete split parts"))?;
    let parts = serde_json::from_str::<Vec<ProjectedSplit>>(raw)
        .map_err(|_| format!("error: transaction {id} has malformed split parts"))?;
    if parts.len() != split_count {
        return Err(format!(
            "error: transaction {id} split count does not match its parts"
        ));
    }
    Ok(parts)
}

fn proposed_splits(
    world: &World,
    id: &str,
    parts: &[Value],
    amount_minor: i64,
) -> Result<Vec<ProjectedSplit>, String> {
    if parts.len() > 50 {
        return Err("error: transaction split count exceeds the command bound".to_owned());
    }
    let mut total = 0_i64;
    let mut projected = Vec::with_capacity(parts.len());
    for (index, part) in parts.iter().enumerate() {
        let object = part
            .as_object()
            .ok_or_else(|| "error: transaction split part is not an object".to_owned())?;
        if let Some(field) = object
            .keys()
            .find(|field| !["category_id", "amount_minor", "memo"].contains(&field.as_str()))
        {
            return Err(format!(
                "error: transaction split part has unknown field `{field}`"
            ));
        }
        let category_id = part
            .get("category_id")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| "error: transaction split category_id is missing".to_owned())?;
        let _ = category_name(world, category_id)?;
        let part_amount = part
            .get("amount_minor")
            .and_then(Value::as_i64)
            .ok_or_else(|| "error: transaction split amount_minor must be an integer".to_owned())?;
        total = total
            .checked_add(part_amount)
            .ok_or_else(|| "error: transaction split amounts overflow".to_owned())?;
        let memo = match part.get("memo") {
            None | Some(Value::Null) => None,
            Some(Value::String(memo)) if memo.len() <= 500 => Some(memo.clone()),
            Some(_) => return Err("error: transaction split memo is invalid".to_owned()),
        };
        projected.push(ProjectedSplit {
            position: (index + 1).to_string(),
            category_id: category_id.to_owned(),
            amount_minor: part_amount,
            memo,
        });
    }
    if total != amount_minor {
        return Err(format!(
            "error: transaction {id} split amounts do not match its amount"
        ));
    }
    Ok(projected)
}

fn same_split_parts(left: &[ProjectedSplit], right: &[ProjectedSplit]) -> bool {
    left.iter().zip(right).all(|(left, right)| {
        left.category_id == right.category_id
            && left.amount_minor == right.amount_minor
            && left.memo == right.memo
    }) && left.len() == right.len()
}

fn apply_split_projection(
    row: &mut Row,
    parts: &[ProjectedSplit],
    first_category_title: Option<String>,
) -> Result<(), String> {
    row.extra.insert("txn_split_count", parts.len().to_string());
    row.extra.insert("txn_splits_complete", "true".to_owned());
    let json_parts = parts
        .iter()
        .map(|part| {
            json!({
                "position": part.position,
                "category_id": part.category_id,
                "amount_minor": part.amount_minor,
                "memo": part.memo,
            })
        })
        .collect::<Vec<_>>();
    row.extra.insert(
        "txn_splits_json",
        serde_json::Value::Array(json_parts).to_string(),
    );
    if let Some(first) = parts.first() {
        let title = first_category_title
            .ok_or_else(|| "error: first split category title is absent".to_owned())?;
        row.fields.insert("category", Val::Text(title));
        row.extra
            .insert("txn_category_id", first.category_id.clone());
    } else {
        row.fields.remove("category");
        row.extra.insert("txn_category_id", String::new());
    }
    Ok(())
}

fn add_transaction(world: &mut World, now: &str, input: &Value) -> Result<Ran, String> {
    only(
        input,
        &[
            "id",
            "account_id",
            "posted_on",
            "amount_minor",
            "title",
            "memo",
            "status",
            "category_id",
            "splits",
            "original_amount_minor",
            "original_currency",
            "arrived_label",
            "arrived_via",
        ],
        "txn.add",
    )?;
    let id = text(input, "id")?;
    if world.rows.keys().any(|(_, existing)| existing == id) {
        return Ok(Ran {
            ok: false,
            output: Value::Null,
            reason: Some("A transaction with that id already exists.".to_owned()),
            predicate: Some("transaction_id_is_free".to_owned()),
            inverse: None,
        });
    }
    let account_id = text(input, "account_id")?;
    let account = world
        .rows
        .get(&(Kind::Account, account_id.to_owned()))
        .filter(|row| !row.trashed)
        .ok_or_else(|| format!("error: account {account_id} is outside the bounded World"))?;
    let account_title = account.name.clone();
    let currency = match account.field("currency") {
        Some(Val::Text(currency)) => currency.clone(),
        _ => return Err("error: account currency is absent from World".to_owned()),
    };
    let posted_on = text(input, "posted_on")?;
    let date = crate::native::world::parse_day(posted_on)
        .ok_or_else(|| format!("error: txn.add date {posted_on} is not a civil day"))?;
    let amount = input
        .get("amount_minor")
        .and_then(Value::as_i64)
        .ok_or_else(|| "error: txn.add amount_minor must be an integer".to_owned())?;
    let title = centraid_vault::commands::money::canonicalize_description(
        input
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or_default(),
    );
    let status_text = input
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("posted");
    let status = Kind::Transaction
        .spec()
        .field("status")
        .and_then(|field| field.model_value(status_text))
        .ok_or_else(|| {
            format!("error: transaction status {status_text} is outside the World vocabulary")
        })?;

    let single_category = input.get("category_id").and_then(Value::as_str);
    let splits = input.get("splits").and_then(Value::as_array);
    if single_category.is_some() && splits.is_some() {
        return Err("error: txn.add cannot specify category_id and splits together".to_owned());
    }
    let (category_id, split_parts) = if let Some(category) = single_category {
        let _ = category_name(world, category)?;
        (
            Some(category.to_owned()),
            vec![ProjectedSplit {
                position: "1".to_owned(),
                category_id: category.to_owned(),
                amount_minor: amount,
                memo: None,
            }],
        )
    } else if let Some(splits) = splits {
        let parts = proposed_splits(world, id, splits, amount)?;
        (parts.first().map(|part| part.category_id.clone()), parts)
    } else {
        (None, Vec::new())
    };
    let mut fields = std::collections::BTreeMap::from([
        ("amount", Val::Money(amount, currency)),
        ("account", Val::Text(account_title)),
        ("status", Val::Enum(status)),
    ]);
    if let Some(category_id) = &category_id {
        fields.insert("category", Val::Text(category_name(world, category_id)?));
    }
    let mut extra = std::collections::BTreeMap::new();
    extra.insert("txn_account_id", account_id.to_owned());
    extra.insert("txn_split_count", split_parts.len().to_string());
    extra.insert("txn_category_id", category_id.unwrap_or_default());
    extra.insert("txn_splits_complete", "true".to_owned());
    extra.insert(
        "txn_splits_json",
        serde_json::to_string(&split_parts)
            .map_err(|_| "error: transaction split projection could not serialize".to_owned())?,
    );
    world.rows.insert(
        (Kind::Transaction, id.to_owned()),
        Row {
            kind: Kind::Transaction,
            id: id.to_owned(),
            name: title,
            date: Some(date),
            fields,
            trashed: false,
            created: now.to_owned(),
            updated: now.to_owned(),
            extra,
        },
    );
    Ok(ok(json!({"id": id})))
}

fn edit_transaction(world: &mut World, now: &str, input: &Value) -> Result<Ran, String> {
    only(
        input,
        &[
            "id",
            "title",
            "posted_on",
            "amount_minor",
            "account_id",
            "status",
            "memo",
            "splits",
            "expected_rev",
        ],
        "txn.edit",
    )?;
    let id = text(input, "id")?;
    let key = (Kind::Transaction, id.to_owned());
    let row = world
        .rows
        .get(&key)
        .filter(|row| !row.trashed)
        .ok_or_else(|| format!("error: transaction {id} is outside the bounded World"))?;
    let split_count = row
        .extra
        .get("txn_split_count")
        .and_then(|count| count.parse::<usize>().ok())
        .ok_or_else(|| format!("error: transaction {id} lacks split metadata"))?;
    let current_amount = match row.fields.get("amount") {
        Some(Val::Money(amount, _)) => *amount,
        _ => return Err(format!("error: transaction {id} lacks amount metadata")),
    };
    let current_account_id = row
        .extra
        .get("txn_account_id")
        .ok_or_else(|| format!("error: transaction {id} lacks account id metadata"))?;
    let account_id = match input.get("account_id") {
        None => None,
        Some(Value::String(account_id)) => Some(account_id.as_str()),
        Some(_) => return Err("error: txn.edit account_id must be text".to_owned()),
    };
    let account_update = account_id
        .map(|account_id| {
            let account = world
                .rows
                .get(&(Kind::Account, account_id.to_owned()))
                .filter(|row| !row.trashed)
                .ok_or_else(|| {
                    format!("error: account {account_id} is outside the bounded World")
                })?;
            let currency = match account.fields.get("currency") {
                Some(Val::Text(currency)) => currency.clone(),
                _ => return Err("error: account currency is absent from World".to_owned()),
            };
            Ok((account.name.clone(), currency))
        })
        .transpose()?;
    let amount = match input.get("amount_minor") {
        None => None,
        Some(value) => Some(
            value
                .as_i64()
                .ok_or_else(|| "error: txn.edit amount_minor must be an integer".to_owned())?,
        ),
    };
    let posted_on = match input.get("posted_on") {
        None => None,
        Some(Value::String(value)) => Some(
            crate::native::world::parse_day(value)
                .ok_or_else(|| "error: txn.edit posted_on must be a civil date".to_owned())?,
        ),
        Some(_) => return Err("error: txn.edit posted_on must be text".to_owned()),
    };
    let title = input
        .get("title")
        .map(|value| -> Result<String, String> {
            let value = value
                .as_str()
                .ok_or_else(|| "error: txn.edit title must be text".to_owned())?;
            Ok(centraid_vault::commands::money::canonicalize_description(
                value,
            ))
        })
        .transpose()?;
    let status = match input.get("status") {
        None => None,
        Some(Value::String(value)) => Some(
            Kind::Transaction
                .spec()
                .field("status")
                .and_then(|field| field.model_value(value))
                .ok_or_else(|| {
                    format!("error: transaction status {value} is outside the World vocabulary")
                })?,
        ),
        Some(_) => return Err("error: txn.edit status must be text".to_owned()),
    };

    let amount_changed = amount.is_some_and(|amount| amount != current_amount);
    let current_splits = transaction_splits(row, id)?;
    let replacement_splits = match input.get("splits") {
        Some(Value::Array(parts)) => Some(proposed_splits(
            world,
            id,
            parts,
            amount.unwrap_or(current_amount),
        )?),
        Some(_) => return Err("error: txn.edit splits must be a list".to_owned()),
        None if amount_changed && split_count > 1 => {
            return Err(format!(
                "error: transaction {id} needs all split parts to edit its amount"
            ));
        }
        None if amount_changed && split_count == 1 => {
            let mut parts = current_splits.clone();
            parts[0].amount_minor = amount.unwrap_or(current_amount);
            Some(parts)
        }
        None => None,
    };
    let resulting_splits = replacement_splits.as_deref().unwrap_or(&current_splits);
    let splits_changed = !same_split_parts(&current_splits, resulting_splits);
    if let Some(amount) = amount.filter(|amount| *amount != current_amount)
        && row.fields.contains_key("transfer")
        && (amount < 0) != (current_amount < 0)
    {
        return Ok(Ran {
            ok: false,
            output: Value::Null,
            reason: Some(
                "A line in a transfer keeps its direction: unlink the transfer first.".to_owned(),
            ),
            predicate: Some("line_edit_is_sound".to_owned()),
            inverse: None,
        });
    }
    let account_changed = account_id.is_some_and(|account_id| account_id != current_account_id);
    if account_changed && row.fields.contains_key("transfer") {
        return Ok(Ran {
            ok: false,
            output: Value::Null,
            reason: Some(
                "A line in a transfer stays in its account: unlink the transfer first.".to_owned(),
            ),
            predicate: Some("line_edit_is_sound".to_owned()),
            inverse: None,
        });
    }
    let status_changed =
        status.is_some_and(|status| row.fields.get("status") != Some(&Val::Enum(status)));
    let title_changed = title.as_ref().is_some_and(|title| title != &row.name);
    let date_changed = posted_on
        .as_ref()
        .is_some_and(|date| row.date.as_ref() != Some(date));
    let changed = amount_changed
        || status_changed
        || title_changed
        || date_changed
        || account_changed
        || splits_changed;
    if changed {
        let first_category_title = resulting_splits
            .first()
            .map(|part| category_name(world, &part.category_id))
            .transpose()?;
        let row = world
            .rows
            .get_mut(&key)
            .expect("transaction was checked above");
        if let Some(title) = title.filter(|_| title_changed) {
            row.name = title;
        }
        if let Some(date) = posted_on.filter(|_| date_changed) {
            row.date = Some(date);
        }
        if let Some(amount) = amount.filter(|_| amount_changed) {
            let currency = account_update
                .as_ref()
                .map(|(_, currency)| currency.as_str())
                .or_else(|| match row.fields.get("amount") {
                    Some(Val::Money(_, currency)) => Some(currency.as_str()),
                    _ => None,
                })
                .ok_or_else(|| "error: transaction currency is absent from World".to_owned())?;
            row.fields
                .insert("amount", Val::Money(amount, currency.to_owned()));
        } else if account_changed
            && let Some((_, currency)) = &account_update
            && let Some(Val::Money(amount, _)) = row.fields.get("amount").cloned()
        {
            row.fields
                .insert("amount", Val::Money(amount, currency.clone()));
        }
        if let Some((account_title, _)) = account_update.filter(|_| account_changed) {
            row.fields.insert("account", Val::Text(account_title));
        }
        if account_changed && let Some(account_id) = account_id {
            row.extra.insert("txn_account_id", account_id.to_owned());
        }
        if let Some(status) = status.filter(|_| status_changed) {
            row.fields.insert("status", Val::Enum(status));
        }
        if splits_changed {
            apply_split_projection(row, resulting_splits, first_category_title)?;
        }
        row.updated = now.to_owned();
    }
    Ok(ok(json!({"id":id,"changed":changed})))
}

fn split_transaction(world: &mut World, input: &Value) -> Result<Ran, String> {
    only(input, &["id", "parts"], "txn.split")?;
    let id = text(input, "id")?;
    let key = (Kind::Transaction, id.to_owned());
    let row = world
        .rows
        .get(&key)
        .filter(|row| !row.trashed)
        .ok_or_else(|| format!("error: transaction {id} is outside the bounded World"))?
        .clone();
    let current_amount = match row.fields.get("amount") {
        Some(Val::Money(amount, _)) => *amount,
        _ => return Err(format!("error: transaction {id} lacks amount metadata")),
    };
    let before = transaction_splits(&row, id)?;
    let raw_parts = input
        .get("parts")
        .and_then(Value::as_array)
        .ok_or_else(|| "error: txn.split parts must be a list".to_owned())?;
    let after = proposed_splits(world, id, raw_parts, current_amount)?;
    if same_split_parts(&before, &after) {
        return Ok(ok(json!({"changed": false, "replaced": null})));
    }
    let title = after
        .first()
        .map(|part| category_name(world, &part.category_id))
        .transpose()?;
    let row = world
        .rows
        .get_mut(&key)
        .expect("transaction was checked above");
    apply_split_projection(row, &after, title)?;
    Ok(ok(json!({
        "changed": true,
        "replaced": {"parts": before.iter().map(|part| json!({
            "category_id": part.category_id,
            "amount_minor": part.amount_minor,
            "memo": part.memo,
        })).collect::<Vec<_>>()}
    })))
}

fn rule_pattern(input: &Value, current: Option<&Value>) -> Result<Value, String> {
    let mut object = current
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    object.insert("v".to_owned(), json!(1));
    for key in ["match", "text", "min", "max", "account_id"] {
        let Some(value) = input.get(key) else {
            continue;
        };
        let stored_key = if key == "account_id" { "account" } else { key };
        if value.is_null() {
            if matches!(key, "min" | "max" | "account_id") {
                object.remove(stored_key);
                continue;
            }
            return Err(format!("error: rule {key} cannot be cleared"));
        }
        let valid = match key {
            "match" | "text" | "account_id" => value.is_string(),
            "min" | "max" => value.as_i64().is_some(),
            _ => false,
        };
        if !valid {
            return Err(format!("error: rule {key} has the wrong value type"));
        }
        object.insert(stored_key.to_owned(), value.clone());
    }
    let kind = object
        .get("match")
        .and_then(Value::as_str)
        .ok_or_else(|| "error: a rule needs match: is | contains | matches".to_owned())?;
    if !matches!(kind, "is" | "contains" | "matches") {
        return Err(format!("error: unsupported rule match kind {kind}"));
    }
    let text = object
        .get("text")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .ok_or_else(|| "error: a rule needs non-empty text".to_owned())?;
    object.insert("text".to_owned(), json!(text));
    for bound in ["min", "max"] {
        if object
            .get(bound)
            .and_then(Value::as_i64)
            .is_some_and(|value| value < 0)
        {
            return Err(format!("error: rule {bound} must be nonnegative"));
        }
    }
    if let (Some(min), Some(max)) = (
        object.get("min").and_then(Value::as_i64),
        object.get("max").and_then(Value::as_i64),
    ) && min > max
    {
        return Err("error: rule minimum exceeds maximum".to_owned());
    }
    Ok(Value::Object(object))
}

fn rule_position(input: &Value, current: Option<&str>) -> Result<f64, String> {
    match input.get("position") {
        Some(value) => value
            .as_f64()
            .filter(|position| position.is_finite() && *position >= 0.0)
            .ok_or_else(|| "error: rule position must be a nonnegative number".to_owned()),
        None => current
            .map(str::parse::<f64>)
            .transpose()
            .map_err(|_| "error: rule position metadata is invalid".to_owned())?
            .ok_or_else(|| "error: rule position is outside the bounded World".to_owned()),
    }
}

fn rule_display_name(input: &Value, current: Option<&str>) -> Result<Option<String>, String> {
    match input.get("display_name") {
        None => Ok(current.map(str::to_owned)),
        Some(Value::Null) => Ok(None),
        Some(Value::String(value)) if !value.trim().is_empty() => Ok(Some(value.trim().to_owned())),
        Some(_) => Err("error: rule display_name must be non-empty text or null".to_owned()),
    }
}

fn validate_rule_account(world: &World, pattern: &Value) -> Result<(), String> {
    if let Some(account) = pattern.get("account").and_then(Value::as_str)
        && world
            .rows
            .get(&(Kind::Account, account.to_owned()))
            .is_none_or(|row| row.trashed)
    {
        return Err("error: rule account is outside the live World".to_owned());
    }
    Ok(())
}

fn rule_account_title(world: &World, pattern: &Value) -> Result<String, String> {
    let Some(account_id) = pattern.get("account").and_then(Value::as_str) else {
        return Ok(String::new());
    };
    world
        .rows
        .get(&(Kind::Account, account_id.to_owned()))
        .filter(|row| !row.trashed)
        .map(|row| row.name.clone())
        .ok_or_else(|| "error: rule account is outside the live World".to_owned())
}

fn add_rule(world: &mut World, now: &str, input: &Value) -> Result<Ran, String> {
    const FIELDS: &[&str] = &[
        "id",
        "match",
        "text",
        "min",
        "max",
        "account_id",
        "category_id",
        "display_name",
        "position",
    ];
    only(input, FIELDS, "rule.add")?;
    let id = text(input, "id")?;
    if world.rows.contains_key(&(Kind::Rule, id.to_owned())) {
        return Ok(Ran {
            ok: false,
            output: Value::Null,
            reason: Some("A rule with that id already exists.".to_owned()),
            predicate: Some("rule_is_new_and_sound".to_owned()),
            inverse: None,
        });
    }
    let category_id = text(input, "category_id")?;
    let category_title = category_name(world, category_id)?;
    let pattern = rule_pattern(input, None)?;
    validate_rule_account(world, &pattern)?;
    let account_title = rule_account_title(world, &pattern)?;
    let display = rule_display_name(input, None)?;
    let position = match input.get("position") {
        Some(value) => value
            .as_f64()
            .filter(|position| position.is_finite() && *position >= 0.0)
            .ok_or_else(|| "error: rule position must be a nonnegative number".to_owned())?,
        None => {
            if world.older.contains(&Kind::Rule) {
                return Err("error: rule positions exceed the bounded World".to_owned());
            }
            world
                .of_kind(Kind::Rule)
                .filter_map(|row| row.extra.get("rule_position")?.parse::<f64>().ok())
                .fold(-1.0_f64, f64::max)
                + 1.0
        }
    };
    let pattern_text = pattern.to_string();
    let mut fields = std::collections::BTreeMap::from([("category", Val::Text(category_title))]);
    fields.insert("position", Val::Real(position.to_string()));
    if let Some(display) = &display {
        fields.insert("display_name", Val::Text(display.clone()));
    }
    let extra = std::collections::BTreeMap::from([
        ("rule_pattern", pattern_text),
        (
            "rule_match",
            pattern["match"].as_str().unwrap_or_default().to_owned(),
        ),
        (
            "rule_min",
            pattern["min"]
                .as_i64()
                .map_or_else(String::new, |n| n.to_string()),
        ),
        (
            "rule_max",
            pattern["max"]
                .as_i64()
                .map_or_else(String::new, |n| n.to_string()),
        ),
        (
            "rule_account_id",
            pattern["account"].as_str().unwrap_or_default().to_owned(),
        ),
        ("rule_account_title", account_title),
        ("rule_category_id", category_id.to_owned()),
        ("rule_display_name", display.clone().unwrap_or_default()),
        ("rule_position", position.to_string()),
        ("rule_created_at", now.to_owned()),
        ("rule_updated_at", String::new()),
    ]);
    world.rows.insert(
        (Kind::Rule, id.to_owned()),
        Row {
            kind: Kind::Rule,
            id: id.to_owned(),
            name: pattern["text"].as_str().unwrap_or_default().to_owned(),
            date: crate::native::dates::Stamp::parse(now),
            fields,
            trashed: false,
            created: now.to_owned(),
            updated: String::new(),
            extra,
        },
    );
    Ok(ok(json!({"id":id,"position":position})))
}

fn edit_rule(world: &mut World, now: &str, input: &Value) -> Result<Ran, String> {
    const FIELDS: &[&str] = &[
        "id",
        "match",
        "text",
        "min",
        "max",
        "account_id",
        "category_id",
        "display_name",
        "position",
    ];
    only(input, FIELDS, "rule.edit")?;
    let id = text(input, "id")?;
    let key = (Kind::Rule, id.to_owned());
    let row = world
        .rows
        .get(&key)
        .ok_or_else(|| format!("error: rule {id} is outside the bounded World"))?;
    let pattern_before: Value = serde_json::from_str(
        row.extra
            .get("rule_pattern")
            .ok_or_else(|| format!("error: rule {id} lacks pattern metadata"))?,
    )
    .map_err(|_| format!("error: rule {id} has invalid pattern metadata"))?;
    let category_before = row
        .extra
        .get("rule_category_id")
        .cloned()
        .ok_or_else(|| format!("error: rule {id} lacks category metadata"))?;
    let display_before = row
        .extra
        .get("rule_display_name")
        .filter(|display| !display.is_empty())
        .cloned();
    let position_before = rule_position(
        &Value::Null,
        row.extra.get("rule_position").map(String::as_str),
    )?;
    let category_id = match input.get("category_id") {
        None => category_before.clone(),
        Some(Value::String(category)) => category.clone(),
        Some(_) => return Err("error: rule category_id must be text".to_owned()),
    };
    let category_title = if input.get("category_id").is_some() {
        category_name(world, &category_id)?
    } else {
        row.fields
            .get("category")
            .and_then(|field| match field {
                Val::Text(title) => Some(title.clone()),
                _ => None,
            })
            .ok_or_else(|| format!("error: rule {id} lacks category title in World"))?
    };
    let pattern = rule_pattern(input, Some(&pattern_before))?;
    validate_rule_account(world, &pattern)?;
    let account_title = rule_account_title(world, &pattern)?;
    let display = rule_display_name(input, display_before.as_deref())?;
    let position = rule_position(input, row.extra.get("rule_position").map(String::as_str))?;
    let pattern_text = pattern.to_string();
    let changed = pattern_text != row.extra["rule_pattern"]
        || category_id != category_before
        || display != display_before
        || position != position_before;
    let mut replaced = serde_json::Map::new();
    if changed {
        for key in ["match", "text", "min", "max"] {
            if input.get(key).is_some() {
                replaced.insert(
                    key.to_owned(),
                    pattern_before.get(key).cloned().unwrap_or(Value::Null),
                );
            }
        }
        if input.get("account_id").is_some() {
            replaced.insert(
                "account_id".to_owned(),
                pattern_before
                    .get("account")
                    .cloned()
                    .unwrap_or(Value::Null),
            );
        }
        if input.get("category_id").is_some() {
            replaced.insert("category_id".to_owned(), json!(category_before));
        }
        if input.get("display_name").is_some() {
            replaced.insert("display_name".to_owned(), json!(display_before));
        }
        if input.get("position").is_some() {
            replaced.insert("position".to_owned(), json!(position_before));
        }
        let row = world.rows.get_mut(&key).expect("rule was checked above");
        row.name = pattern["text"].as_str().unwrap_or_default().to_owned();
        row.fields.insert("category", Val::Text(category_title));
        row.fields
            .insert("position", Val::Real(position.to_string()));
        if let Some(display) = &display {
            row.fields
                .insert("display_name", Val::Text(display.clone()));
        } else {
            row.fields.remove("display_name");
        }
        row.extra.insert("rule_pattern", pattern_text);
        row.extra.insert(
            "rule_match",
            pattern["match"].as_str().unwrap_or_default().to_owned(),
        );
        row.extra.insert(
            "rule_min",
            pattern["min"]
                .as_i64()
                .map_or_else(String::new, |n| n.to_string()),
        );
        row.extra.insert(
            "rule_max",
            pattern["max"]
                .as_i64()
                .map_or_else(String::new, |n| n.to_string()),
        );
        row.extra.insert(
            "rule_account_id",
            pattern["account"].as_str().unwrap_or_default().to_owned(),
        );
        row.extra.insert("rule_account_title", account_title);
        row.extra.insert("rule_category_id", category_id);
        row.extra
            .insert("rule_display_name", display.clone().unwrap_or_default());
        row.extra.insert("rule_position", position.to_string());
        let _ = now; // `rule` is not an entity and Vault leaves its entity timestamp unchanged.
    }
    Ok(ok(
        json!({"id":id,"changed":changed,"replaced":changed.then_some(Value::Object(replaced))}),
    ))
}

fn delete_rule(world: &mut World, input: &Value) -> Result<Ran, String> {
    only(input, &["id"], "rule.delete")?;
    let id = text(input, "id")?;
    let key = (Kind::Rule, id.to_owned());
    let Some(row) = world.rows.get(&key) else {
        return Ok(ok(json!({"deleted":false,"replaced":Value::Null})));
    };
    let pattern: Value = serde_json::from_str(
        row.extra
            .get("rule_pattern")
            .ok_or_else(|| format!("error: rule {id} lacks pattern metadata"))?,
    )
    .map_err(|_| format!("error: rule {id} has invalid pattern metadata"))?;
    let replaced = json!({
        "id": id,
        "match": pattern.get("match").and_then(Value::as_str).unwrap_or_default(),
        "text": centraid_vault::commands::rule::normalise(pattern.get("text").and_then(Value::as_str).unwrap_or_default()),
        "min": pattern.get("min").cloned().unwrap_or(Value::Null),
        "max": pattern.get("max").cloned().unwrap_or(Value::Null),
        "account_id": pattern.get("account").cloned().unwrap_or(Value::Null),
        "category_id": row.extra.get("rule_category_id").cloned().unwrap_or_default(),
        "display_name": row.extra.get("rule_display_name").filter(|display| !display.is_empty()),
        "position": row.extra.get("rule_position").and_then(|value| value.parse::<f64>().ok()).unwrap_or_default(),
    });
    world.rows.remove(&key);
    Ok(ok(json!({"deleted":true,"replaced":replaced})))
}

fn categorize_transactions(world: &mut World, now: &str, input: &Value) -> Result<Ran, String> {
    only(
        input,
        &["ids", "category_id", "expected_rev"],
        "txn.categorize",
    )?;
    let ids = input
        .get("ids")
        .and_then(Value::as_array)
        .ok_or_else(|| "error: txn.categorize ids must be a list".to_owned())?;
    if ids.len() > 50 {
        return Err("error: txn.categorize exceeds the 50-row command bound".to_owned());
    }
    let target_id = match input.get("category_id") {
        None | Some(Value::Null) => None,
        Some(Value::String(id)) => {
            let _ = category_name(world, id)?;
            Some(id.clone())
        }
        Some(_) => return Err("error: txn.categorize category_id must be text or null".to_owned()),
    };
    let mut seen = std::collections::BTreeSet::new();
    let mut changed_ids = Vec::new();
    let mut old_category: Option<Option<String>> = None;
    let mut uniform = true;
    for value in ids {
        let id = value
            .as_str()
            .ok_or_else(|| "error: txn.categorize id must be text".to_owned())?;
        if !seen.insert(id.to_owned()) {
            continue;
        }
        let key = (Kind::Transaction, id.to_owned());
        let row = world
            .rows
            .get(&key)
            .filter(|row| !row.trashed)
            .ok_or_else(|| format!("error: transaction {id} is outside the bounded World"))?;
        let before_parts = transaction_splits(row, id)?;
        let amount_minor = match row.fields.get("amount") {
            Some(Val::Money(amount, _)) => *amount,
            _ => return Err(format!("error: transaction {id} lacks amount metadata")),
        };
        let after_parts = target_id
            .as_ref()
            .map(|category_id| {
                vec![ProjectedSplit {
                    position: "1".to_owned(),
                    category_id: category_id.clone(),
                    amount_minor,
                    memo: (before_parts.len() == 1)
                        .then(|| before_parts[0].memo.clone())
                        .flatten(),
                }]
            })
            .unwrap_or_default();
        let changed = !same_split_parts(&before_parts, &after_parts);
        if !changed {
            continue;
        }
        let before = match before_parts.as_slice() {
            [] => Some(None),
            [only] => Some(Some(only.category_id.clone())),
            _ => None,
        };
        match (old_category.as_ref(), before) {
            (_, None) => uniform = false,
            (Some(previous), Some(before)) if *previous != before => uniform = false,
            (None, Some(before)) => old_category = Some(before),
            _ => {}
        }
        let title = after_parts
            .first()
            .map(|part| category_name(world, &part.category_id))
            .transpose()?;
        let row = world.rows.get_mut(&key).expect("row was checked above");
        apply_split_projection(row, &after_parts, title)?;
        row.updated = now.to_owned();
        changed_ids.push(id.to_owned());
    }
    let changed_count = changed_ids.len();
    let replaced = if uniform {
        old_category.map(|category_id| json!({"ids":changed_ids,"category_id":category_id}))
    } else {
        None
    };
    Ok(ok(json!({"changed":changed_count,"replaced":replaced})))
}

fn add_category(world: &mut World, now: &str, input: &Value) -> Result<Ran, String> {
    only(input, &["id", "title", "parent_id"], "category.add")?;
    let id = text(input, "id")?;
    let title = centraid_vault::commands::money::canonicalize_description(text(input, "title")?);
    if title.is_empty() {
        return Err("error: category title is empty after normalization".to_owned());
    }
    let key = match input.get("parent_id") {
        None | Some(Value::Null) => centraid_vault::model::fold_label(&title),
        Some(Value::String(parent)) => {
            let parent = world
                .rows
                .get(&(Kind::Category, parent.clone()))
                .filter(|row| !row.trashed)
                .ok_or_else(|| "error: category parent is outside the bounded World".to_owned())?;
            if parent.fields.contains_key("group") {
                return Err("error: a category can only be placed under a group".to_owned());
            }
            let group_key = match parent.fields.get("key") {
                Some(Val::Text(key)) => key,
                _ => return Err("error: parent group key is absent from World".to_owned()),
            };
            format!("{group_key}.{}", centraid_vault::model::fold_label(&title))
        }
        Some(_) => return Err("error: category parent_id must be text or null".to_owned()),
    };
    if world.rows.keys().any(|(_, existing)| existing == id) {
        return Ok(Ran {
            ok: false,
            output: Value::Null,
            reason: Some("that id is already in use".to_owned()),
            predicate: Some("entity_id_is_free".to_owned()),
            inverse: None,
        });
    }
    if world
        .of_kind(Kind::Category)
        .any(|row| row.field("key") == Some(&Val::Text(key.clone())))
    {
        return Ok(Ran {
            ok: false,
            output: Value::Null,
            reason: Some("There is already a category with that name there.".to_owned()),
            predicate: Some("category_is_new_and_under_a_group".to_owned()),
            inverse: None,
        });
    }
    let mut fields = std::collections::BTreeMap::from([("key", Val::Text(key))]);
    if let Some(Value::String(parent_id)) = input.get("parent_id") {
        let parent = world
            .rows
            .get(&(Kind::Category, parent_id.clone()))
            .expect("parent validated above");
        fields.insert("group", Val::Text(parent.name.clone()));
    }
    world.rows.insert(
        (Kind::Category, id.to_owned()),
        Row {
            kind: Kind::Category,
            id: id.to_owned(),
            name: title,
            date: None,
            fields,
            trashed: false,
            created: now.to_owned(),
            updated: now.to_owned(),
            extra: Default::default(),
        },
    );
    Ok(ok(json!({"id":id})))
}

fn set_opening(world: &mut World, input: &Value) -> Result<Ran, String> {
    only(
        input,
        &["id", "opening_minor", "opening_on"],
        "account.set_opening",
    )?;
    let id = text(input, "id")?;
    let key = (Kind::Account, id.to_owned());
    let Some(row) = world.rows.get_mut(&key) else {
        return Err(format!("error: account {id} is outside the bounded World"));
    };
    if row.trashed {
        return Err(format!("error: account {id} is trashed"));
    }
    let currency = match row.fields.get("currency") {
        Some(Val::Text(currency)) => currency.clone(),
        _ => return Err("error: account currency is absent from World".to_owned()),
    };
    let amount = input
        .get("opening_minor")
        .and_then(Value::as_i64)
        .ok_or_else(|| "error: opening_minor must be an integer".to_owned())?;
    let on = match input.get("opening_on") {
        None | Some(Value::Null) => None,
        Some(Value::String(value))
            if crate::native::dates::Stamp::parse(value)
                .is_some_and(|stamp| stamp.time.is_none()) =>
        {
            Some(value.clone())
        }
        Some(_) => return Err("error: opening_on must be a civil date or null".to_owned()),
    };
    if amount != 0 && on.is_none() {
        return Err("error: an opening balance needs its day".to_owned());
    }
    let changed = row.fields.get("opening") != Some(&Val::Money(amount, currency.clone()))
        || row.fields.get("opening_on").and_then(|value| match value {
            Val::Text(text) => Some(text.as_str()),
            _ => None,
        }) != on.as_deref();
    row.fields.insert("opening", Val::Money(amount, currency));
    match on {
        Some(value) => {
            row.fields.insert("opening_on", Val::Text(value));
        }
        None => {
            row.fields.remove("opening_on");
        }
    }
    Ok(ok(json!({"id": id, "changed": changed})))
}

fn set_budget(world: &mut World, input: &Value) -> Result<Ran, String> {
    only(
        input,
        &["month", "category_id", "amount_minor", "carry"],
        "budget.set",
    )?;
    let month = text(input, "month")?;
    let month_bytes = month.as_bytes();
    let valid_month = month_bytes.len() == 7
        && month_bytes[..4].iter().all(u8::is_ascii_digit)
        && month_bytes[4] == b'-'
        && month_bytes[5..].iter().all(u8::is_ascii_digit)
        && (1..=12).contains(&((month_bytes[5] - b'0') * 10 + month_bytes[6] - b'0'));
    if !valid_month {
        return Err("error: budget month is not YYYY-MM".to_owned());
    }
    let category = text(input, "category_id")?;
    let category_title = world
        .rows
        .get(&(Kind::Category, category.to_owned()))
        .filter(|row| !row.trashed)
        .map(|row| row.name.clone())
        .ok_or_else(|| format!("error: category {category} is outside the bounded World"))?;
    let id = format!("{category}:{month}");
    let key = (Kind::Budget, id.clone());
    let previous = world.rows.get(&key).cloned();
    let amount = match input.get("amount_minor") {
        Some(Value::Null) => None,
        Some(value) => Some(
            value
                .as_i64()
                .ok_or_else(|| "error: amount_minor must be integer or null".to_owned())?,
        ),
        None => return Err("error: budget.set requires amount_minor".to_owned()),
    };
    let carry = input
        .get("carry")
        .map(|value| {
            value
                .as_bool()
                .ok_or_else(|| "error: carry must be boolean".to_owned())
        })
        .transpose()?;
    let previous_pair = previous
        .as_ref()
        .and_then(|row| match row.fields.get("amount") {
            Some(Val::Money(amount, _)) => {
                Some((*amount, row.fields.get("carry") == Some(&Val::Bool(true))))
            }
            _ => None,
        });
    match amount {
        None => {
            let changed = world.rows.remove(&key).is_some();
            let replaced = changed
                .then(|| {
                    previous_pair.map(
                        |(amount_minor, carry)| json!({"amount_minor":amount_minor,"carry":carry}),
                    )
                })
                .flatten();
            Ok(ok(
                json!({"changed":changed,"replaced":replaced,"budget_undo":changed.then(|| json!({"category_id":category,"month":month,"expected_current":null,"restore":previous_pair.map(|(amount_minor,carry)| json!({"amount_minor":amount_minor,"carry":carry}))}))}),
            ))
        }
        Some(amount) => {
            if amount < 0 {
                return Err("error: budget amount cannot be negative".to_owned());
            }
            let carry_value = carry
                .or_else(|| previous_pair.map(|(_, carry)| carry))
                .unwrap_or(false);
            let changed = previous_pair != Some((amount, carry_value));
            let mut fields = std::collections::BTreeMap::new();
            fields.insert("amount", Val::Money(amount, world.currency.clone()));
            fields.insert("carry", Val::Bool(carry_value));
            world.rows.insert(
                key,
                Row {
                    kind: Kind::Budget,
                    name: format!("{category_title} {month}"),
                    id,
                    date: None,
                    fields,
                    trashed: false,
                    created: String::new(),
                    updated: String::new(),
                    extra: Default::default(),
                },
            );
            let current = json!({"amount_minor":amount,"carry":carry_value});
            Ok(ok(
                json!({"changed":changed,"replaced":changed.then(|| previous_pair.map(|(amount_minor,carry)| json!({"amount_minor":amount_minor,"carry":carry}))).flatten(),"budget_undo":changed.then(|| json!({"category_id":category,"month":month,"expected_current":current,"restore":previous_pair.map(|(amount_minor,carry)| json!({"amount_minor":amount_minor,"carry":carry}))}))}),
            ))
        }
    }
}

fn set_carry(world: &mut World, input: &Value) -> Result<Ran, String> {
    only(
        input,
        &["month", "category_id", "carry"],
        "budget.set_carry",
    )?;
    let month = text(input, "month")?;
    let category = text(input, "category_id")?;
    let carry = bool(input, "carry")?;
    let key = (Kind::Budget, format!("{category}:{month}"));
    let row = world.rows.get_mut(&key).ok_or_else(|| {
        format!("error: budget {category} for {month} is outside the bounded World")
    })?;
    let Some(Val::Money(amount, _currency)) = row.fields.get("amount").cloned() else {
        return Err("error: budget amount is absent from World".to_owned());
    };
    let previous = row.fields.get("carry") == Some(&Val::Bool(true));
    let changed = previous != carry;
    row.fields.insert("carry", Val::Bool(carry));
    let after = json!({"amount_minor":amount,"carry":carry});
    Ok(ok(
        json!({"changed":changed,"replaced":changed.then_some(json!({"carry":previous})),"budget_undo":changed.then(|| json!({"category_id":category,"month":month,"expected_current":after,"restore":{"amount_minor":amount,"carry":previous}}))}),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn row(kind: Kind, id: &str, name: &str, fields: BTreeMap<&'static str, Val>) -> Row {
        Row {
            kind,
            id: id.to_owned(),
            name: name.to_owned(),
            date: None,
            fields,
            trashed: false,
            created: String::new(),
            updated: String::new(),
            extra: BTreeMap::new(),
        }
    }

    #[test]
    fn budget_set_and_carry_patch_exact_visible_rows_and_noop_truthfully() {
        let mut world = World {
            currency: "USD".to_owned(),
            ..World::default()
        };
        world.rows.insert(
            (Kind::Category, "food".to_owned()),
            row(Kind::Category, "food", "Food", BTreeMap::new()),
        );

        let added = apply(
            &mut world,
            "2026-11-28T10:00:00.000Z",
            "budget.set",
            &json!({
                "category_id":"food", "month":"2026-11", "amount_minor":12000, "carry":false
            }),
        )
        .expect("budget can be projected");
        assert_eq!(added.output["changed"], true);
        assert_eq!(
            world.rows[&(Kind::Budget, "food:2026-11".to_owned())].fields["amount"],
            Val::Money(12000, "USD".to_owned())
        );

        let no_op = apply(
            &mut world,
            "2026-11-28T10:00:00.000Z",
            "budget.set",
            &json!({
                "category_id":"food", "month":"2026-11", "amount_minor":12000
            }),
        )
        .expect("same budget can be projected");
        assert_eq!(no_op.output["changed"], false);

        let carried = apply(
            &mut world,
            "2026-11-28T10:00:00.000Z",
            "budget.set_carry",
            &json!({
                "category_id":"food", "month":"2026-11", "carry":true
            }),
        )
        .expect("carry can be projected");
        assert_eq!(carried.output["changed"], true);
        assert_eq!(
            world.rows[&(Kind::Budget, "food:2026-11".to_owned())].fields["carry"],
            Val::Bool(true)
        );
    }

    #[test]
    fn account_opening_updates_only_the_visible_opening_fields() {
        let mut world = World {
            currency: "USD".to_owned(),
            ..World::default()
        };
        let fields = BTreeMap::from([
            ("currency", Val::Text("USD".to_owned())),
            ("opening", Val::Money(0, "USD".to_owned())),
        ]);
        world.rows.insert(
            (Kind::Account, "checking".to_owned()),
            row(Kind::Account, "checking", "Checking", fields),
        );
        let result = apply(
            &mut world,
            "2026-11-28T10:00:00.000Z",
            "account.set_opening",
            &json!({
                "id":"checking", "opening_minor":45000, "opening_on":"2026-11-01"
            }),
        )
        .expect("opening balance can be projected");
        assert_eq!(result.output["changed"], true);
        let account = &world.rows[&(Kind::Account, "checking".to_owned())];
        assert_eq!(
            account.fields["opening"],
            Val::Money(45000, "USD".to_owned())
        );
        assert_eq!(
            account.fields["opening_on"],
            Val::Text("2026-11-01".to_owned())
        );
    }

    #[test]
    fn category_add_projects_its_persisted_folded_key_and_group_name() {
        let mut world = World::default();
        world.rows.insert(
            (Kind::Category, "group-food".to_owned()),
            row(
                Kind::Category,
                "group-food",
                "Food",
                BTreeMap::from([("key", Val::Text("food".to_owned()))]),
            ),
        );
        let result = apply(
            &mut world,
            "2026-11-28T10:00:00.000Z",
            "category.add",
            &json!({"id":"cat-coffee","title":" Coffee  Shops ","parent_id":"group-food"}),
        )
        .expect("category is fully represented");
        assert_eq!(result.output["id"], "cat-coffee");
        let category = &world.rows[&(Kind::Category, "cat-coffee".to_owned())];
        assert_eq!(category.name, "Coffee Shops");
        assert_eq!(
            category.fields["key"],
            Val::Text("food.coffee shops".to_owned())
        );
        assert_eq!(category.fields["group"], Val::Text("Food".to_owned()));
    }

    #[test]
    fn rule_add_edit_delete_preserve_the_exact_world_projection() {
        let mut world = World::default();
        world.rows.insert(
            (Kind::Category, "coffee-category".to_owned()),
            row(Kind::Category, "coffee-category", "Coffee", BTreeMap::new()),
        );
        let added = apply(
            &mut world,
            "2026-11-28T10:00:00.000Z",
            "rule.add",
            &json!({
                "id":"coffee-rule", "match":"contains", "text":"Blue Bottle",
                "category_id":"coffee-category", "min":100, "display_name":"Cafe"
            }),
        )
        .expect("rule facts are represented in World");
        assert_eq!(added.output["position"], 0.0);
        let key = (Kind::Rule, "coffee-rule".to_owned());
        let added_rule = &world.rows[&key];
        assert_eq!(added_rule.name, "Blue Bottle");
        assert_eq!(
            added_rule.fields["category"],
            Val::Text("Coffee".to_owned())
        );
        assert_eq!(added_rule.extra["rule_min"], "100");
        assert_eq!(added_rule.extra["rule_display_name"], "Cafe");

        let edited = apply(
            &mut world,
            "2026-11-28T10:01:00.000Z",
            "rule.edit",
            &json!({"id":"coffee-rule", "text":"Blue Bottle Coffee", "display_name":null}),
        )
        .expect("rule edit has its stored predicate");
        assert_eq!(edited.output["changed"], true);
        assert_eq!(edited.output["replaced"]["text"], "Blue Bottle");
        assert_eq!(edited.output["replaced"]["display_name"], "Cafe");
        let edited_rule = &world.rows[&key];
        assert_eq!(edited_rule.name, "Blue Bottle Coffee");
        assert_eq!(edited_rule.extra["rule_display_name"], "");

        let deleted = apply(
            &mut world,
            "2026-11-28T10:02:00.000Z",
            "rule.delete",
            &json!({"id":"coffee-rule"}),
        )
        .expect("rule deletion is represented");
        assert_eq!(deleted.output["deleted"], true);
        assert_eq!(deleted.output["replaced"]["text"], "BLUE BOTTLE COFFEE");
        assert!(!world.rows.contains_key(&key));
    }

    #[test]
    fn transaction_edit_and_split_project_exact_parts_and_reject_invalid_totals() {
        let mut world = World::default();
        world.rows.insert(
            (Kind::Account, "checking".to_owned()),
            row(
                Kind::Account,
                "checking",
                "Checking",
                BTreeMap::from([("currency", Val::Text("USD".to_owned()))]),
            ),
        );
        world.rows.insert(
            (Kind::Account, "savings".to_owned()),
            row(
                Kind::Account,
                "savings",
                "Savings",
                BTreeMap::from([("currency", Val::Text("EUR".to_owned()))]),
            ),
        );
        let mut txn = row(
            Kind::Transaction,
            "txn",
            "Dinner",
            BTreeMap::from([
                ("amount", Val::Money(-1250, "USD".to_owned())),
                ("account", Val::Text("Checking".to_owned())),
                ("status", Val::Enum("posted")),
                ("category", Val::Text("Food".to_owned())),
            ]),
        );
        txn.date = crate::native::world::parse_day("2026-11-27");
        txn.extra.insert("txn_split_count", "1".to_owned());
        txn.extra.insert("txn_account_id", "checking".to_owned());
        txn.extra.insert("txn_category_id", "food".to_owned());
        txn.extra.insert("txn_splits_complete", "true".to_owned());
        txn.extra.insert(
            "txn_splits_json",
            r#"[{"position":"1","category_id":"food","amount_minor":-1250,"memo":null}]"#
                .to_owned(),
        );
        world.rows.insert(
            (Kind::Category, "food".to_owned()),
            row(Kind::Category, "food", "Food", BTreeMap::new()),
        );
        world.rows.insert(
            (Kind::Category, "dining".to_owned()),
            row(Kind::Category, "dining", "Dining", BTreeMap::new()),
        );
        world
            .rows
            .insert((Kind::Transaction, "txn".to_owned()), txn);

        let result = apply(
            &mut world,
            "2026-11-28T10:00:00.000Z",
            "txn.edit",
            &json!({
                "id":"txn", "title":" Lunch ", "posted_on":"2026-11-28",
                "amount_minor":-1500, "account_id":"savings", "status":"pending"
            }),
        )
        .expect("visible transaction fields can be projected");
        assert_eq!(result.output["changed"], true);
        let txn = &world.rows[&(Kind::Transaction, "txn".to_owned())];
        assert_eq!(txn.name, "Lunch");
        assert_eq!(txn.date, crate::native::world::parse_day("2026-11-28"));
        assert_eq!(txn.fields["amount"], Val::Money(-1500, "EUR".to_owned()));
        assert_eq!(txn.fields["account"], Val::Text("Savings".to_owned()));
        assert_eq!(txn.fields["status"], Val::Enum("pending"));
        assert_eq!(txn.fields["category"], Val::Text("Food".to_owned()));
        assert_eq!(txn.updated, "2026-11-28T10:00:00.000Z");

        let split = apply(
            &mut world,
            "2026-11-28T10:01:00.000Z",
            "txn.split",
            &json!({"id":"txn", "parts": [
                {"category_id":"food","amount_minor":-1000,"memo":"main"},
                {"category_id":"dining","amount_minor":-500}
            ]}),
        );
        assert!(split.is_ok());
        let projected = &world.rows[&(Kind::Transaction, "txn".to_owned())];
        assert_eq!(projected.extra["txn_split_count"], "2");
        assert_eq!(projected.fields["category"], Val::Text("Food".to_owned()));
        assert_eq!(projected.extra["txn_category_id"], "food");
        let parts = transaction_splits(projected, "txn").unwrap();
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].amount_minor, -1000);
        assert_eq!(parts[0].memo.as_deref(), Some("main"));
        assert_eq!(parts[1].category_id, "dining");

        let snapshot = projected.clone();
        assert!(
            apply(
                &mut world,
                "2026-11-28T10:02:00.000Z",
                "txn.split",
                &json!({"id":"txn", "parts": [{"category_id":"food","amount_minor":-1499}]}),
            )
            .is_err()
        );
        assert_eq!(world.rows[&(Kind::Transaction, "txn".to_owned())], snapshot);
    }

    #[test]
    fn transaction_and_rule_commands_fail_closed_when_world_omits_fields() {
        let mut world = World::default();
        for command in [
            "txn.add",
            "txn.edit",
            "txn.categorize",
            "txn.split",
            "rule.add",
            "rule.edit",
            "rule.delete",
        ] {
            assert!(
                apply(&mut world, "2026-11-28T10:00:00.000Z", command, &json!({})).is_err(),
                "{command} must not invent an incomplete Money row"
            );
        }
    }
}
