use super::said::Said;
use centraid_domain::apps::{chat, entity, health, money};
use centraid_domain::read::{Args, Read, ReadError, door::run_on};
use centraid_vault::{VaultError, rusqlite::Connection};
use serde_json::{Value, json};

/// The one row a by-key read finds on `conn`, if any: the connection may be a commit's own, so a
/// preview sees what the commit wrote.
fn one<R: 'static>(
    conn: &Connection,
    read: &Read<R>,
    args: &Args,
) -> centraid_vault::Result<Option<R>> {
    run_on(conn, read, args)
        .map(|answer| answer.rows.into_iter().next())
        .map_err(|error: ReadError| VaultError::Invariant {
            context: error.to_string(),
        })
}

pub(super) fn snapshot(conn: &Connection, id: &str) -> centraid_vault::Result<Value> {
    if let Some(key) = id.strip_prefix("aux:") {
        let key: Auxiliary = serde_json::from_str(key).map_err(|e| VaultError::InvalidInput {
            name: "assist.snapshot".into(),
            detail: e.to_string(),
        })?;
        return key.state(conn);
    }
    if let Some((thread, ordinal)) = id.strip_prefix("proposal/").and_then(|v| v.split_once('/')) {
        let ordinal: i64 = ordinal.parse().map_err(|_| VaultError::InvalidInput {
            name: "assist.confirm".into(),
            detail: "Invalid originating turn".into(),
        })?;
        let turn = one(
            conn,
            &chat::PROPOSAL_TURN,
            &Args::new().text("thread", thread).int("ordinal", ordinal),
        )?;
        return Ok(turn.map_or(Value::Null, |turn| {
            json!([turn.outcome, turn.created_at, turn.text])
        }));
    }
    let Some(marks) = one(conn, &entity::MARKS, &Args::new().text("id", id))? else {
        return Ok(Value::Null);
    };
    let (kind, version) = (marks.kind, marks.version);
    if kind == "locker_item" || kind == "locker" {
        return Err(VaultError::InvalidInput {
            name: "assist.preview".into(),
            detail: "Open Locker to change a private item.".into(),
        });
    }
    if centraid_domain::chat::KINDS
        .iter()
        .any(|k| k.id == kind && k.app == "health")
        && kind == "workout"
        && let Some(store) = centraid_vault::commands::workout::followed_by(conn, id)?
    {
        return Err(VaultError::InvalidInput {
            name: "assist.preview".into(),
            detail: format!("This workout comes from {store}. Change it in {store}."),
        });
    }
    let mut state = centraid_vault::history::current_state(conn, id)?.unwrap_or_else(|| json!({}));
    state["kind"] = kind.into();
    state["version"] = version.into();
    state["trashed"] = marks.trashed.into();
    state["starred"] = marks.starred.into();
    state["archived"] = marks.archived.into();
    Ok(state)
}

pub(super) struct Receipt {
    pub touched: std::collections::BTreeSet<String>,
    pub fallback: centraid_api_proto::core_v1::AssistUndo,
    pub output: Value,
}

/// Build inverses from the committed transaction's revision heads. Repeated edits to a row share
/// a single history version; its earliest step owns the undo so the whole chain reverses once.
pub(super) fn undo(
    receipts: Vec<Receipt>,
    settled: &[centraid_vault::SettledEntity],
) -> (Vec<centraid_api_proto::core_v1::AssistUndo>, bool) {
    use centraid_api_proto::core_v1::AssistUndo;
    let mut covered = std::collections::BTreeSet::new();
    let mut complete = true;
    let mut undos = Vec::new();
    for Receipt {
        touched,
        fallback,
        output,
    } in receipts
    {
        let mut fields = serde_json::Map::new();
        let mut items = Vec::new();
        let mut trash = Vec::new();
        for entity in settled.iter().filter(|row| touched.contains(&row.id)) {
            if covered.insert(entity.id.clone()) {
                if entity.created {
                    trash.push(json!({"id":entity.id,"expected_rev":entity.edit_version}));
                } else {
                    items.push(json!({"id":entity.id,"seq":entity.revision_head,"expected_rev":entity.edit_version}));
                }
            }
        }
        if !items.is_empty() {
            fields.insert("items".into(), items.into());
        }
        if !trash.is_empty() {
            fields.insert("trash_items".into(), trash.into());
        }
        for (single, list) in [
            ("budget_undo", "budgets"),
            ("measurement_undo", "measurements"),
            ("checkpoint_undo", "checkpoints"),
        ] {
            if let Some(value) = output.get(single).filter(|v| !v.is_null()) {
                fields.insert(list.into(), json!([value]));
            }
        }
        for key in ["checkpoints", "statement_layouts"] {
            if let Some(list) = output
                .get(key)
                .and_then(Value::as_array)
                .filter(|v| !v.is_empty())
            {
                fields
                    .entry(key)
                    .or_insert_with(|| json!([]))
                    .as_array_mut()
                    .expect("receipt array")
                    .extend(list.iter().cloned());
            }
        }
        let inverse = if fields.is_empty() {
            fallback
        } else {
            AssistUndo {
                app: crate::shell::ID.into(),
                action: "history.restore_many".into(),
                input: crate::act::input_to_wire(&fields),
            }
        };
        if inverse.action.is_empty()
            && !(output.get("changed") == Some(&Value::Bool(false))
                || !touched.is_empty() && touched.iter().all(|id| covered.contains(id)))
        {
            complete = false;
        }
        undos.push(inverse);
    }
    (undos, complete)
}

#[derive(serde::Serialize, serde::Deserialize)]
enum Auxiliary {
    Budget {
        category: String,
        month: String,
        #[serde(default = "default_budget_currency")]
        currency: String,
    },
    Checkpoint {
        account: String,
        day: String,
    },
    Measurement {
        person: String,
        day: String,
        metric: String,
    },
}
fn default_budget_currency() -> String {
    "USD".to_owned()
}
impl Auxiliary {
    fn state(&self, conn: &Connection) -> centraid_vault::Result<Value> {
        match self {
            Self::Measurement {
                person,
                day,
                metric,
            } => Ok(one(
                conn,
                &health::MEASUREMENT_STATE,
                &Args::new()
                    .text("person", person)
                    .day("day", day)
                    .text("metric", metric),
            )?
            .map_or(Value::Null, |row| {
                json!({
                    "value": row.value,
                    "manual_value": row.manual_value,
                    "stated": row.stated_value,
                    "origin_id": row.origin_id,
                })
            })),
            Self::Budget {
                category,
                month,
                currency,
            } => Ok(one(
                conn,
                &money::BUDGET_STATE,
                &Args::new()
                    .text("category", category)
                    .text("month", month)
                    .text("currency", currency),
            )?
            .map_or(
                Value::Null,
                |row| json!({ "amount": centraid_vault::commands::money::decimal(row.amount_minor, currency), "carry": row.carry }),
            )),
            Self::Checkpoint { account, day } => Ok(one(
                conn,
                &money::CHECKPOINT_BALANCE,
                &Args::new().text("account", account).day("day", day),
            )?
            .map_or(Value::Null, |row| Value::String(centraid_vault::commands::money::decimal(
                row.balance_minor, &currency_of(conn, account).unwrap_or_default()
            )))),
        }
    }
}

pub(super) fn protect_measurement(
    conn: &Connection,
    command: &str,
    input: &serde_json::Map<String, Value>,
) -> centraid_vault::Result<()> {
    let reject = |detail: String| VaultError::InvalidInput {
        name: "assist.health".into(),
        detail,
    };
    let check = |person: Option<&str>, day: &str, metric: &str| -> centraid_vault::Result<()> {
        let person = match person {
            Some(person) => person.to_owned(),
            None => one(conn, &entity::VAULT_INFO, &Args::new())?
                .map(|vault| vault.self_id)
                .unwrap_or_default(),
        };
        let source = one(
            conn,
            &health::STATED_SOURCE,
            &Args::new()
                .text("person", person)
                .day("day", day)
                .text("metric", metric),
        )?
        .map(|row| row.label);
        if let Some(store) = source {
            return Err(reject(format!(
                "This figure comes from {store}. Change it in {store}."
            )));
        }
        Ok(())
    };
    if command.starts_with("measurement.") {
        if !matches!(command, "measurement.add" | "measurement.clear") {
            return Err(reject(
                "Only manually logged figures can be changed here.".into(),
            ));
        }
        let named = input
            .get("id")
            .and_then(Value::as_str)
            .and_then(|v| v.split_once(':'));
        if let Some((day, metric)) =
            named.or_else(|| Some((input.get("day")?.as_str()?, input.get("metric")?.as_str()?)))
        {
            check(input.get("person_id").and_then(Value::as_str), day, metric)?;
        }
    }
    if command == "history.restore_many"
        && let Some(items) = input.get("measurements").and_then(Value::as_array)
    {
        for item in items {
            check(
                item["person_id"].as_str(),
                item["day"].as_str().unwrap_or_default(),
                item["metric"].as_str().unwrap_or_default(),
            )?;
        }
    }
    Ok(())
}

pub(super) fn auxiliary_changes(
    conn: &Connection,
    output: &Value,
    pre: &mut std::collections::BTreeMap<String, String>,
) -> Vec<String> {
    let mut changes = Vec::new();
    let mut record = |key: Auxiliary, before: &Value, after: &Value| {
        let encoded = serde_json::to_string(&key).expect("serializable receipt key");
        pre.entry(format!("aux:{encoded}"))
            .or_insert_with(|| digest(before));
        changes.extend(key.line(conn, before, after));
    };
    if let Some(v) = output.get("measurement_undo")
        && let (Some(person), Some(day), Some(metric)) = (
            v["person_id"].as_str(),
            v["day"].as_str(),
            v["metric"].as_str(),
        )
    {
        record(
            Auxiliary::Measurement {
                person: person.into(),
                day: day.into(),
                metric: metric.into(),
            },
            &v["restore"],
            &v["expected_current"],
        );
    }
    if let Some(v) = output.get("budget_undo")
        && let (Some(category), Some(month)) = (v["category_id"].as_str(), v["month"].as_str())
    {
        record(
            Auxiliary::Budget {
                category: category.into(),
                month: month.into(),
                currency: v["currency"].as_str().unwrap_or("USD").into(),
            },
            &v["restore"],
            &v["expected_current"],
        );
    }
    for v in output.get("checkpoint_undo").into_iter().chain(
        output
            .get("checkpoints")
            .and_then(Value::as_array)
            .into_iter()
            .flatten(),
    ) {
        if let (Some(account), Some(day)) = (v["account_id"].as_str(), v["day"].as_str()) {
            record(
                Auxiliary::Checkpoint {
                    account: account.into(),
                    day: day.into(),
                },
                &v["restore_balance"],
                &v["expected_balance"],
            );
        }
    }
    changes
}

impl Auxiliary {
    fn line(&self, conn: &Connection, before: &Value, after: &Value) -> Option<String> {
        let (name, from, to) = match self {
            Self::Measurement { metric, .. } => {
                let figure = |state: &Value| {
                    state
                        .get("value")
                        .unwrap_or(state)
                        .as_f64()
                        .map_or_else(|| "empty".to_owned(), |value| Said::figure(metric, value))
                };
                (
                    Said::human_metric_title(metric),
                    figure(before),
                    figure(after),
                )
            }
            Self::Budget { currency, .. } => {
                let amount = |state: &Value| {
                    state
                        .get("amount")
                        .unwrap_or(state)
                        .as_str()
                        .and_then(|amount| decimal_text(amount, currency))
                        .unwrap_or_else(|| "empty".to_owned())
                };
                let mut parts = Vec::new();
                let from = amount(before);
                let to = amount(after);
                if from != to {
                    parts.push(format!("Budget: {from} → {to}"));
                }
                if let Some(after_carry) = after.get("carry").and_then(Value::as_bool) {
                    let before_carry = before
                        .get("carry")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    if before_carry != after_carry {
                        parts.push(format!(
                            "Rollover: {} → {}",
                            if before_carry { "on" } else { "off" },
                            if after_carry { "on" } else { "off" }
                        ));
                    }
                }
                return (!parts.is_empty()).then(|| parts.join("\n"));
            }
            Self::Checkpoint { account, .. } => {
                let currency = currency_of(conn, account);
                let amount = |state: &Value| {
                    state
                        .as_str()
                        .and_then(|amount| decimal_text(amount, currency.as_deref()?))
                        .unwrap_or_else(|| "empty".to_owned())
                };
                ("Balance".to_owned(), amount(before), amount(after))
            }
        };
        (from != to).then(|| format!("{name}: {from} → {to}"))
    }
}

pub(super) fn decimal_text(amount: &str, code: &str) -> Option<String> {
    let exponent = u32::from(centraid_domain::money::minor_units(code));
    centraid_domain::money::parse_signed(amount, exponent, "en")
        .map(|minor| money_text(minor, code))
}

pub(super) fn money_text(minor: i64, code: &str) -> String {
    let exponent = u32::from(centraid_domain::money::minor_units(code));
    centraid_domain::money::format(
        &centraid_domain::money::Amount::new(minor, code, exponent),
        "en",
    )
}

fn currency_of(conn: &Connection, account: &str) -> Option<String> {
    one(
        conn,
        &money::CURRENCY_OF,
        &Args::new().text("account", account).text("id", ""),
    )
    .ok()
    .flatten()
    .map(|row| row.currency)
}

pub(super) fn digest(state: &Value) -> String {
    blake3::hash(state.to_string().as_bytes())
        .to_hex()
        .to_string()
}

pub(super) fn describe(before: &Value, after: &Value) -> String {
    fn label(value: &Value) -> String {
        match value {
            Value::Null => "empty".into(),
            Value::String(text) => text.chars().take(120).collect(),
            Value::Array(_) | Value::Object(_) => value.to_string().chars().take(120).collect(),
            v => v.to_string(),
        }
    }
    fn currency<'a>(a: &'a Value, b: &'a Value) -> Option<&'a str> {
        b["currency"].as_str().or(a["currency"].as_str())
    }
    fn walk(lines: &mut Vec<String>, path: &str, a: &Value, b: &Value, currency_of: Option<&str>) {
        if a == b || lines.len() >= 20 {
            return;
        }
        if a.is_object() || b.is_object() {
            let keys: std::collections::BTreeSet<_> = a
                .as_object()
                .into_iter()
                .chain(b.as_object())
                .flat_map(|m| m.keys())
                .collect();
            for key in keys {
                if matches!(key.as_str(), "version" | "kind" | "id") {
                    continue;
                }
                walk(lines, key, &a[key], &b[key], currency(a, b));
            }
        } else {
            let name = path.replace('_', " ");
            let said = |value: &Value| match (value.as_i64(), currency_of) {
                (Some(minor), Some(currency)) if path.ends_with("_minor") => {
                    super::reply::amount(minor, currency)
                }
                _ => label(value),
            };
            lines.push(format!("{name}: {} → {}", said(a), said(b)));
        }
    }
    let mut lines = Vec::new();
    walk(&mut lines, "item", before, after, None);
    lines.join("\n")
}
