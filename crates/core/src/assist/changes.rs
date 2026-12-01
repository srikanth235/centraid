use centraid_vault::{
    VaultError,
    rusqlite::{Connection, OptionalExtension},
};
use serde_json::{Value, json};

pub(super) fn snapshot(
    conn: &Connection,
    id: &str,
    allow_health: bool,
) -> centraid_vault::Result<Value> {
    if let Some(key) = id.strip_prefix("aux:") {
        let key: Auxiliary = serde_json::from_str(key).map_err(|e| VaultError::InvalidInput {
            name: "assist.snapshot".into(),
            detail: e.to_string(),
        })?;
        if matches!(key, Auxiliary::Measurement { .. }) && !allow_health {
            return Err(VaultError::InvalidInput {
                name: "assist.health".into(),
                detail: "Allow Health in this chat first.".into(),
            });
        }
        return key.state(conn);
    }
    if let Some((thread, ordinal)) = id.strip_prefix("proposal/").and_then(|v| v.split_once('/')) {
        let thread = centraid_vault::id::parse_id_bytes(thread)?;
        let ordinal: i64 = ordinal.parse().map_err(|_| VaultError::InvalidInput {
            name: "assist.confirm".into(),
            detail: "Invalid originating turn".into(),
        })?;
        return Ok(conn.query_row("SELECT m.outcome,m.created_at,m.text FROM message m JOIN entity e ON e.id=m.thread_id AND e.deleted_at IS NULL WHERE m.thread_id=?1 AND m.ordinal=?2",centraid_vault::rusqlite::params![thread,ordinal],|r|Ok(json!([r.get::<_,String>(0)?,r.get::<_,i64>(1)?,r.get::<_,String>(2)?]))).optional()?.unwrap_or(Value::Null));
    }
    let bytes = centraid_vault::id::parse_id_bytes(id)?;
    let flags: Option<EntityFlags> = conn.prepare_cached(
        "SELECT kind,edit_version,deleted_at,starred_at,pinned_at,archived_at FROM entity WHERE id=?1"
    )?.query_row([bytes],|r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?))).optional()?;
    let Some((kind, version, deleted, starred, pinned, archived)) = flags else {
        return Ok(Value::Null);
    };
    if kind == "locker_item" || kind == "locker" {
        return Err(VaultError::InvalidInput {
            name: "assist.preview".into(),
            detail: "Open Locker to change a private item.".into(),
        });
    }
    if centraid_domain::chat::KINDS
        .iter()
        .any(|k| k.entity == kind && k.app == "health")
    {
        if !allow_health {
            return Err(VaultError::InvalidInput {
                name: "assist.preview".into(),
                detail: "To change Health here, turn on Allow Health in this chat.".into(),
            });
        }
        if kind == "workout"
            && let Some(store) = centraid_vault::commands::workout::followed_by(conn, id)?
        {
            return Err(VaultError::InvalidInput {
                name: "assist.preview".into(),
                detail: format!("This workout comes from {store}. Change it in {store}."),
            });
        }
    }
    let mut state = centraid_vault::history::current_state(conn, id)?.unwrap_or_else(|| json!({}));
    state["kind"] = kind.into();
    state["version"] = version.into();
    state["trashed"] = deleted.is_some().into();
    state["starred"] = starred.is_some().into();
    state["pinned"] = pinned.is_some().into();
    state["archived"] = archived.is_some().into();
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
impl Auxiliary {
    fn state(&self, conn: &Connection) -> centraid_vault::Result<Value> {
        match self {
            Self::Measurement {
                person,
                day,
                metric,
            } => {
                let id = centraid_vault::id::parse_id_bytes(person)?;
                Ok(conn.query_row("SELECT value,manual_value,stated_value,origin_id FROM measurement WHERE person_id=?1 AND day=?2 AND metric=?3",centraid_vault::rusqlite::params![id,day,metric],|r|Ok(json!({"value":r.get::<_,Option<f64>>(0)?,"manual_value":r.get::<_,Option<f64>>(1)?,"stated":r.get::<_,Option<f64>>(2)?,"origin_id":centraid_vault::id::get_opt_id(r,3)?}))).optional()?.unwrap_or(Value::Null))
            }
            Self::Budget { category, month } => {
                let id = centraid_vault::id::parse_id_bytes(category)?;
                Ok(conn.query_row("SELECT amount_minor,carry FROM budget WHERE category_id=?1 AND month=?2",centraid_vault::rusqlite::params![id,month],|r|Ok(json!({"amount_minor":r.get::<_,i64>(0)?,"carry":r.get::<_,bool>(1)?}))).optional()?.unwrap_or(Value::Null))
            }
            Self::Checkpoint { account, day } => {
                let id = centraid_vault::id::parse_id_bytes(account)?;
                Ok(conn
                    .query_row(
                        "SELECT balance_minor FROM checkpoint WHERE account_id=?1 AND day=?2",
                        centraid_vault::rusqlite::params![id, day],
                        |r| r.get::<_, i64>(0),
                    )
                    .optional()?
                    .into())
            }
        }
    }
}

pub(super) fn protect_measurement(
    conn: &Connection,
    command: &str,
    input: &serde_json::Map<String, Value>,
    allow_health: bool,
) -> centraid_vault::Result<()> {
    let reject = |detail: String| VaultError::InvalidInput {
        name: "assist.health".into(),
        detail,
    };
    let check = |person: Option<&str>, day: &str, metric: &str| -> centraid_vault::Result<()> {
        if !allow_health {
            return Err(reject("Allow Health in this chat first.".into()));
        }
        let person = person.map(centraid_vault::id::parse_id_bytes).transpose()?;
        let source:Option<String>=conn.query_row("SELECT coalesce(o.label,'the health store') FROM measurement m LEFT JOIN origin o ON o.id=m.origin_id WHERE m.person_id=coalesce(?1,(SELECT self_id FROM vault WHERE id=1)) AND m.day=?2 AND m.metric=?3 AND m.stated_value IS NOT NULL",centraid_vault::rusqlite::params![person,day,metric],|r|r.get(0)).optional()?;
        if let Some(store) = source {
            return Err(reject(format!(
                "This figure comes from {store}. Change it in {store}."
            )));
        }
        Ok(())
    };
    if command.starts_with("measurement.") {
        if !matches!(command, "measurement.log" | "measurement.clear") {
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
    output: &Value,
    pre: &mut std::collections::BTreeMap<String, String>,
) -> Vec<String> {
    let mut changes = Vec::new();
    let mut record = |key: Auxiliary, before: &Value, after: &Value| {
        let encoded = serde_json::to_string(&key).expect("serializable receipt key");
        pre.entry(format!("aux:{encoded}"))
            .or_insert_with(|| digest(before));
        changes.push(describe(before, after));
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
                &v["restore_balance_minor"],
                &v["expected_balance_minor"],
            );
        }
    }
    changes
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
    fn walk(lines: &mut Vec<String>, path: &str, a: &Value, b: &Value) {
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
                walk(lines, key, &a[key], &b[key]);
            }
        } else {
            let name = path.replace('_', " ");
            lines.push(format!("{name}: {} → {}", label(a), label(b)));
        }
    }
    let mut lines = Vec::new();
    walk(&mut lines, "item", before, after);
    lines.join("\n")
}
/// An entity's kind, edit version and its deleted, starred, pinned and archived stamps.
type EntityFlags = (String, i64, Option<i64>, Option<i64>, Option<i64>, Option<i64>);

