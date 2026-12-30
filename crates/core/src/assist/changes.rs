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
        .any(|k| k.entity == kind && k.app == "health")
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
                |row| json!({ "amount_minor": row.amount_minor, "carry": row.carry }),
            )),
            Self::Checkpoint { account, day } => Ok(one(
                conn,
                &money::CHECKPOINT_BALANCE,
                &Args::new().text("account", account).day("day", day),
            )?
            .map_or(Value::Null, |row| Value::from(row.balance_minor))),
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
                &v["restore_balance_minor"],
                &v["expected_balance_minor"],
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
                        .get("amount_minor")
                        .unwrap_or(state)
                        .as_i64()
                        .map_or_else(|| "empty".to_owned(), |minor| money_text(minor, currency))
                };
                ("Budget".to_owned(), amount(before), amount(after))
            }
            Self::Checkpoint { account, .. } => {
                let currency = currency_of(conn, account);
                let amount = |state: &Value| {
                    state.as_i64().map_or_else(
                        || "empty".to_owned(),
                        |minor| money_text(minor, currency.as_deref().unwrap_or_default()),
                    )
                };
                ("Balance".to_owned(), amount(before), amount(after))
            }
        };
        (from != to).then(|| format!("{name}: {from} → {to}"))
    }
}

fn money_text(minor: i64, code: &str) -> String {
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

const UNSHOWN: &[&str] = &[
    "version",
    "kind",
    "id",
    "timing",
    "due_timing",
    "zone",
    "trashed",
    "starred",
    "archived",
    "position",
    "rule_supported",
    "series_id",
    "busy",
    "long",
    "lat",
    "lon",
    "location_lat",
    "location_lon",
    "origin_id",
    "blob",
    "n",
];

fn column_name(column: &str, kind: &str) -> String {
    let name = match column {
        "title" => "Title",
        "body" => "Text",
        "description" | "notes" => "Notes",
        "location" | "location_name" => "Location",
        "url" => "Link",
        "due" => "Due",
        "rule" => "Repeats",
        "posted_on" | "day" => "Date",
        "amount_minor" => "Amount",
        "opening_minor" => "Opening balance",
        "scheduled_on" => "Scheduled",
        "availability" => "Shows as",
        "travel_min" => "Travel time",
        "moving_s" => "Duration",
        "distance_m" => "Distance",
        "parent_id" => match kind {
            "task" => "List",
            "event" => "Calendar",
            "note" => "Notebook",
            _ => "Folder",
        },
        "account_id" => "Account",
        "category_id" => "Category",
        "place_id" => "Place",
        "person_id" => "Person",
        "type_id" => "Type",
        "section_id" => "Section",
        other => {
            let spaced = other.trim_end_matches("_id").replace('_', " ");
            let mut chars = spaced.chars();
            return chars.next().map_or_else(String::new, |first| {
                first.to_uppercase().collect::<String>() + chars.as_str()
            });
        }
    };
    name.to_owned()
}

fn moved(lines: &mut Vec<(String, Value, Value)>, column: &str, a: &Value, b: &Value) {
    if a == b || lines.len() >= 40 || UNSHOWN.contains(&column) {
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
            moved(lines, key, &a[key], &b[key]);
        }
    } else if !a.is_array() && !b.is_array() && !column.ends_with("_at") {
        lines.push((column.to_owned(), a.clone(), b.clone()));
    }
}

fn said_value(
    conn: &Connection,
    said: Option<&Said>,
    column: &str,
    currency: Option<&str>,
    value: &Value,
) -> Option<String> {
    Some(match value {
        Value::Null => "empty".into(),
        Value::Bool(yes) => if *yes { "yes" } else { "no" }.into(),
        Value::String(text) if column == "rule" => {
            let words = Said::human_rule(text)?;
            words
                .strip_prefix("Repeats ")
                .map_or_else(|| "yes".to_owned(), str::to_owned)
        }
        Value::String(text) if column.ends_with("_id") => {
            one(conn, &entity::NAMEABLE, &Args::new().text("id", text))
                .ok()
                .flatten()?
                .title
        }
        Value::String(text) => said
            .and_then(|s| s.when(text))
            .unwrap_or_else(|| text.chars().take(120).collect()),
        Value::Number(number) if column.ends_with("_minor") => {
            money_text(number.as_i64()?, currency?)
        }
        Value::Number(number) if column == "moving_s" => Said::human_duration_s(number.as_i64()?)?,
        other => other.to_string(),
    })
}

fn event_time(said: Option<&Said>, state: &Value) -> String {
    let event = &state["event"];
    let Some(starts) = event["starts"].as_str() else {
        return "empty".to_owned();
    };
    let ends = event["ends"].as_str();
    said.and_then(|s| s.event_span(starts, ends))
        .unwrap_or_else(|| starts.to_owned())
}

fn short_date(raw: &str) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    if let Some(mmdd) = raw.strip_prefix("--")
        && let Some((m, d)) = mmdd.split_once('-')
        && let (Ok(m), Ok(d)) = (m.parse::<usize>(), d.parse::<u8>())
        && let Some(mon) = MONTHS.get(m.checked_sub(1).unwrap_or(12))
    {
        return format!("{d} {mon}");
    }
    Said::human_iso_date(raw).unwrap_or_else(|| raw.to_owned())
}

fn opt_text<'a>(row: &'a Value, key: &str) -> Option<&'a str> {
    row.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn array_rows<'a>(state: &'a Value, key: &str) -> &'a [Value] {
    state
        .get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn entity_title(conn: &Connection, id: &str) -> Option<String> {
    one(conn, &entity::NAMEABLE, &Args::new().text("id", id))
        .ok()
        .flatten()
        .map(|row| row.title)
}

fn format_contact_point(row: &Value) -> String {
    let word = match opt_text(row, "kind").unwrap_or_default() {
        "phone" => "Phone",
        "email" => "Email",
        "address" => "Address",
        "url" => "Website",
        _ => "Handle",
    };
    let value = opt_text(row, "value").unwrap_or_default();
    match opt_text(row, "label") {
        Some(label) => format!("{word} ({label}): {value}"),
        None => format!("{word}: {value}"),
    }
}

fn format_person_date(row: &Value) -> (String, String) {
    let word = match opt_text(row, "kind").unwrap_or_default() {
        "birthday" => "Birthday",
        "anniversary" => "Anniversary",
        _ => "Date",
    };
    let head = match opt_text(row, "label") {
        Some(label) => format!("{word} ({label})"),
        None => word.to_owned(),
    };
    let date = opt_text(row, "date").map_or_else(String::new, short_date);
    (head, date)
}

fn format_person_org(row: &Value) -> String {
    let org = opt_text(row, "org");
    let role = opt_text(row, "role");
    let dept = opt_text(row, "department");
    match (role, dept, org) {
        (Some(r), Some(d), Some(o)) => format!("{r}, {d} · {o}"),
        (Some(r), None, Some(o)) => format!("{r} · {o}"),
        (None, Some(d), Some(o)) => format!("{d} · {o}"),
        (Some(r), _, None) => r.to_owned(),
        (None, Some(d), None) => d.to_owned(),
        (None, None, Some(o)) => o.to_owned(),
        (None, None, None) => String::new(),
    }
}

fn format_guest(conn: &Connection, row: &Value) -> String {
    opt_text(row, "person_id")
        .and_then(|id| entity_title(conn, id))
        .or_else(|| opt_text(row, "name").map(str::to_owned))
        .or_else(|| opt_text(row, "address").map(str::to_owned))
        .unwrap_or_else(|| "Guest".to_owned())
}

fn row_key(row: &Value, fallback_fields: &[&str]) -> String {
    if let Some(id) = opt_text(row, "id") {
        return id.to_owned();
    }
    fallback_fields
        .iter()
        .map(|k| opt_text(row, k).unwrap_or_default())
        .collect::<Vec<_>>()
        .join("\u{1f}")
}

fn index_rows<'a>(
    rows: &'a [Value],
    fallback_fields: &[&str],
) -> std::collections::BTreeMap<String, &'a Value> {
    rows.iter()
        .map(|row| (row_key(row, fallback_fields), row))
        .collect()
}

fn describe_arrays(
    conn: &Connection,
    before: &Value,
    after: &Value,
    currency: Option<&str>,
    lines: &mut Vec<String>,
) {
    let before_cp = array_rows(before, "contact_point");
    let after_cp = array_rows(after, "contact_point");
    if before_cp != after_cp {
        let old = index_rows(before_cp, &["kind", "value", "label"]);
        let new = index_rows(after_cp, &["kind", "value", "label"]);
        for (key, row) in &new {
            let formatted = format_contact_point(row);
            match old.get(key) {
                None => lines.push(formatted),
                Some(prev) if *prev != *row => {
                    let prev_fmt = format_contact_point(prev);
                    if prev_fmt != formatted {
                        lines.push(format!("{prev_fmt} → {formatted}"));
                    } else if row.get("preferred") != prev.get("preferred")
                        && row.get("preferred").and_then(Value::as_i64) == Some(1)
                    {
                        lines.push(format!("{formatted} (preferred)"));
                    }
                }
                Some(_) => {}
            }
        }
        for (key, row) in &old {
            if !new.contains_key(key) {
                lines.push(format!("Removed {}", format_contact_point(row)));
            }
        }
    }

    let before_splits = array_rows(before, "txn_split");
    let after_splits = array_rows(after, "txn_split");
    if before_splits != after_splits {
        if after_splits.is_empty() {
            lines.push("Splits: empty".to_owned());
        } else {
            let cur = currency.unwrap_or_default();
            let parts: Vec<String> = after_splits
                .iter()
                .map(|split| {
                    let cat = opt_text(split, "category_id")
                        .and_then(|id| entity_title(conn, id))
                        .unwrap_or_else(|| "Uncategorized".to_owned());
                    match split.get("amount_minor").and_then(Value::as_i64) {
                        Some(minor) if !cur.is_empty() => {
                            format!("{cat} {}", money_text(minor.saturating_abs(), cur))
                        }
                        _ => cat,
                    }
                })
                .collect();
            lines.push(format!("Splits: {}", parts.join(" · ")));
        }
    }

    let before_guests = array_rows(before, "event_guest");
    let after_guests = array_rows(after, "event_guest");
    if before_guests != after_guests {
        let old = index_rows(before_guests, &["person_id", "address", "name"]);
        let new = index_rows(after_guests, &["person_id", "address", "name"]);
        let mut added = Vec::new();
        let mut removed = Vec::new();
        for (key, row) in &new {
            let name = format_guest(conn, row);
            match old.get(key) {
                None => added.push(name),
                Some(prev) if prev.get("status") != row.get("status") => {
                    let from = opt_text(prev, "status").unwrap_or("none");
                    let to = opt_text(row, "status").unwrap_or("none");
                    lines.push(format!("{name}: {from} → {to}"));
                }
                Some(_) => {}
            }
        }
        for (key, row) in &old {
            if !new.contains_key(key) {
                removed.push(format_guest(conn, row));
            }
        }
        if !added.is_empty() {
            lines.push(format!("Guests: {}", added.join(", ")));
        }
        if !removed.is_empty() {
            lines.push(format!("Removed guests: {}", removed.join(", ")));
        }
    }

    let before_dates = array_rows(before, "person_date");
    let after_dates = array_rows(after, "person_date");
    if before_dates != after_dates {
        let old = index_rows(before_dates, &["kind", "label", "date"]);
        let new = index_rows(after_dates, &["kind", "label", "date"]);
        for (key, row) in &new {
            let (head, date) = format_person_date(row);
            match old.get(key) {
                None => lines.push(format!("{head}: {date}")),
                Some(prev) if *prev != *row => {
                    let (_, prev_date) = format_person_date(prev);
                    lines.push(format!("{head}: {prev_date} → {date}"));
                }
                Some(_) => {}
            }
        }
        for (key, row) in &old {
            if !new.contains_key(key) {
                let (head, date) = format_person_date(row);
                lines.push(format!("Removed {head}: {date}"));
            }
        }
    }

    let before_orgs = array_rows(before, "person_org");
    let after_orgs = array_rows(after, "person_org");
    if before_orgs != after_orgs {
        let old = index_rows(before_orgs, &["org", "role", "department"]);
        let new = index_rows(after_orgs, &["org", "role", "department"]);
        for (key, row) in &new {
            let fmt = format_person_org(row);
            if fmt.is_empty() {
                continue;
            }
            match old.get(key) {
                None => lines.push(format!("Work: {fmt}")),
                Some(prev) if *prev != *row => {
                    let prev_fmt = format_person_org(prev);
                    if prev_fmt != fmt {
                        lines.push(format!("Work: {prev_fmt} → {fmt}"));
                    }
                }
                Some(_) => {}
            }
        }
        for (key, row) in &old {
            if !new.contains_key(key) {
                let fmt = format_person_org(row);
                if !fmt.is_empty() {
                    lines.push(format!("Removed work: {fmt}"));
                }
            }
        }
    }

    let before_rels = array_rows(before, "person_relationship");
    let after_rels = array_rows(after, "person_relationship");
    if before_rels != after_rels {
        let old = index_rows(before_rels, &["kind", "related_id", "name"]);
        let new = index_rows(after_rels, &["kind", "related_id", "name"]);
        let fmt_rel = |row: &Value| {
            let name = opt_text(row, "related_id")
                .and_then(|id| entity_title(conn, id))
                .or_else(|| opt_text(row, "name").map(str::to_owned))
                .unwrap_or_default();
            let rel = opt_text(row, "kind").unwrap_or("related");
            if name.is_empty() {
                rel.to_owned()
            } else {
                format!("{name} ({rel})")
            }
        };
        for (key, row) in &new {
            match old.get(key) {
                None => lines.push(format!("Relationship: {}", fmt_rel(row))),
                Some(prev) if *prev != *row => {
                    lines.push(format!(
                        "Relationship: {} → {}",
                        fmt_rel(prev),
                        fmt_rel(row)
                    ));
                }
                Some(_) => {}
            }
        }
        for (key, row) in &old {
            if !new.contains_key(key) {
                lines.push(format!("Removed relationship: {}", fmt_rel(row)));
            }
        }
    }
}

/// The lines of an edit as a member reads them: `Name: before → after`.
pub(super) fn describe(
    conn: &Connection,
    before: &Value,
    after: &Value,
    said: Option<&Said>,
) -> String {
    let kind = after["kind"]
        .as_str()
        .or(before["kind"].as_str())
        .unwrap_or_default();
    let account = after["txn"]["account_id"]
        .as_str()
        .or(before["txn"]["account_id"].as_str());
    let currency = after["account"]["currency"]
        .as_str()
        .map(str::to_owned)
        .or_else(|| currency_of(conn, account?));
    let mut columns = Vec::new();
    moved(&mut columns, "item", before, after);
    let mut lines = Vec::new();
    let mut timed = false;
    for (column, a, b) in columns {
        if matches!(column.as_str(), "starts" | "ends") {
            if !timed {
                let (from, to) = (event_time(said, before), event_time(said, after));
                lines.push(format!("When: {from} → {to}"));
                timed = true;
            }
            continue;
        }
        let closed = |v: &Value| matches!(v.as_str(), Some("done" | "cancelled" | "completed"));
        if column == "status" && (closed(&a) || closed(&b)) {
            continue;
        }
        let value = |v: &Value| said_value(conn, said, &column, currency.as_deref(), v);
        if let (Some(from), Some(to)) = (value(&a), value(&b)) {
            lines.push(format!("{}: {from} → {to}", column_name(&column, kind)));
        }
    }
    describe_arrays(conn, before, after, currency.as_deref(), &mut lines);
    lines.truncate(20);
    lines.join("\n")
}
