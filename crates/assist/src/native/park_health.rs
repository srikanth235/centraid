//! Shadow patches for the health commands whose result is visible in `World`.
//!
//! This module deliberately handles only shapes it can reproduce from the current World. A
//! measurement is keyed by its day and metric, and a workout requires the title and id the
//! command will persist. `touch.log` creates an internal row that is not a model `Kind`, and this
//! patch API cannot mint its id, so it remains an explicit unsupported command.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::native::door::Ran;
use crate::native::meta::Kind;
use crate::native::world::{Edge, Row, Val, World};

const RAW_VALUE: &str = "measurement_raw_value";
const STATED_VALUE: &str = "measurement_stated_value";
const ORIGIN_ID: &str = "measurement_origin_id";

/// Apply one supported Health command to the model-facing world.
pub(crate) fn apply(
    world: &mut World,
    now: &str,
    command: &str,
    input: &Value,
) -> Result<Ran, String> {
    match command {
        "measurement.log" => measurement_log(world, now, input),
        "measurement.clear" => measurement_clear(world, input),
        "workout.log" => workout_log(world, now, input),
        "touch.log" => Err("error: park has no World patch for touch.log".to_owned()),
        other => Err(format!("error: park_health has no patch for {other}")),
    }
}

fn measurement_log(world: &mut World, now: &str, input: &Value) -> Result<Ran, String> {
    let (day, metric) = measurement_key(input)?;
    let today = crate::native::world::local_stamp(&world.zone, now)
        .ok_or_else(|| "error: park cannot determine the member's local day".to_owned())?
        .date;
    let floor = today
        .checked_sub(jiff::Span::new().days(crate::native::world::HEALTH_DAYS))
        .map_err(|error| format!("error: health window is out of range: {error}"))?;
    let day_date = day
        .parse::<jiff::civil::Date>()
        .map_err(|error| format!("error: invalid measurement day: {error}"))?;
    if day_date < floor || day_date >= today {
        return Err(format!(
            "error: measurement day {day} is outside the completed Health rows in World"
        ));
    }
    let person = input
        .get("person_id")
        .and_then(Value::as_str)
        .unwrap_or(&world.me);
    if person != world.me {
        return Err("error: park can only patch the current member's measurements".to_owned());
    }
    let raw = input
        .get("value")
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite() && *value >= 0.0)
        .ok_or_else(|| "error: measurement.log requires a finite non-negative value".to_owned())?;
    let key = (Kind::DailyFigure, format!("{day}:{metric}"));
    let previous = world.rows.get(&key).cloned();
    let previous_state = measurement_state(previous.as_ref());
    let previous_raw = previous
        .as_ref()
        .and_then(|row| row.extra.get(RAW_VALUE))
        .and_then(|value| value.parse::<f64>().ok())
        .or_else(|| {
            previous
                .as_ref()
                .and_then(|row| row.fields.get("value"))
                .and_then(number)
        });
    let changed = previous_raw.is_none_or(|held| held.to_bits() != raw.to_bits());
    let replaced = previous_raw.map(Value::from);

    let mut row = previous.unwrap_or_else(|| Row {
        kind: Kind::DailyFigure,
        id: key.1.clone(),
        name: metric.clone(),
        date: crate::native::world::parse_day(&day),
        fields: BTreeMap::new(),
        trashed: false,
        created: String::new(),
        updated: String::new(),
        extra: BTreeMap::new(),
    });
    let metric_model = Kind::DailyFigure
        .spec()
        .field("metric")
        .and_then(|field| field.model_value(&metric))
        .ok_or_else(|| format!("error: `{metric}` is not a daily metric"))?;
    row.name = metric_model.to_owned();
    row.date = crate::native::world::parse_day(&day);
    row.fields.insert("metric", Val::Enum(metric_model));
    row.fields.insert("value", Val::Num(raw.round() as i64));
    row.extra.insert(RAW_VALUE, raw.to_string());
    world.rows.insert(key, row);

    let current = measurement_state(
        world
            .rows
            .get(&(Kind::DailyFigure, format!("{day}:{metric}"))),
    );
    Ok(ok(json!({
        "id": format!("{day}:{metric}"),
        "day": day,
        "metric": metric,
        "value": raw,
        "changed": changed,
        "replaced": replaced,
        "measurement_undo": changed.then(|| json!({
            "person_id": person,
            "day": day,
            "metric": metric,
            "expected_current": current,
            "restore": previous_state
        }))
    })))
}

fn measurement_clear(world: &mut World, input: &Value) -> Result<Ran, String> {
    let (day, metric) = measurement_key(input)?;
    let person = input
        .get("person_id")
        .and_then(Value::as_str)
        .unwrap_or(&world.me);
    if person != world.me {
        return Err("error: park can only patch the current member's measurements".to_owned());
    }
    let key = (Kind::DailyFigure, format!("{day}:{metric}"));
    let Some(row) = world.rows.get(&key).cloned() else {
        return Err(format!(
            "error: measurement {day}:{metric} is not in the bounded World"
        ));
    };
    let before = measurement_state(Some(&row));
    let raw = row
        .extra
        .get(RAW_VALUE)
        .and_then(|value| value.parse::<f64>().ok())
        .or_else(|| row.fields.get("value").and_then(number))
        .ok_or_else(|| "error: the held measurement has no numeric value".to_owned())?;
    let stated = row
        .extra
        .get(STATED_VALUE)
        .and_then(|value| value.parse::<f64>().ok());
    let origin = row.extra.get(ORIGIN_ID).filter(|value| !value.is_empty());
    let changed = origin.is_none() || stated.is_some_and(|held| held.to_bits() != raw.to_bits());
    if changed {
        if origin.is_some() {
            if let Some(stated) = stated {
                let row = world.rows.get_mut(&key).expect("row was just checked");
                row.fields.insert("value", Val::Num(stated.round() as i64));
                row.extra.insert(RAW_VALUE, stated.to_string());
            }
        } else {
            world.rows.remove(&key);
        }
    }
    let after = measurement_state(world.rows.get(&key));
    Ok(ok(json!({
        "id": format!("{day}:{metric}"),
        "day": day,
        "metric": metric,
        "changed": changed,
        "replaced": raw,
        "measurement_undo": changed.then(|| json!({
            "person_id": person,
            "day": day,
            "metric": metric,
            "expected_current": after,
            "restore": before
        }))
    })))
}

fn workout_log(world: &mut World, now: &str, input: &Value) -> Result<Ran, String> {
    let id = input
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.trim().is_empty())
        .ok_or_else(|| "error: park cannot predict workout.log without its minted id".to_owned())?;
    let title = input
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|title| !title.is_empty())
        .ok_or_else(|| {
            "error: park needs an explicit workout title to patch this row".to_owned()
        })?;
    if world.rows.keys().any(|(_, existing)| existing == id) {
        return Err("error: workout.log id is already present in World".to_owned());
    }
    let starts = input
        .get("starts")
        .and_then(Value::as_str)
        .ok_or_else(|| "error: workout.log requires starts".to_owned())?;
    let date = crate::native::world::local_stamp(&world.zone, starts)
        .ok_or_else(|| format!("error: `{starts}` is not an instant"))?;
    let people = input
        .get("with")
        .and_then(Value::as_array)
        .map(|people| {
            people
                .iter()
                .map(|person| {
                    person
                        .as_str()
                        .filter(|id| world.rows.contains_key(&(Kind::Person, (*id).to_owned())))
                        .map(str::to_owned)
                        .ok_or_else(|| {
                            "error: workout.log names a person outside the visible World".to_owned()
                        })
                })
                .collect::<Result<Vec<_>, _>>()
        })
        .transpose()?
        .unwrap_or_default();
    if people.len() > 50 {
        return Err("error: workout.log exceeds the 50-person shadow bound".to_owned());
    }
    let mut fields = BTreeMap::new();
    for (wire, model) in [
        ("moving_s", "moving"),
        ("distance_m", "distance"),
        ("energy_kcal", "energy"),
        ("heart_bpm", "heart_rate"),
        ("climb_m", "climb"),
    ] {
        if let Some(value) = input.get(wire).and_then(Value::as_f64) {
            if !value.is_finite() || value < 0.0 {
                return Err(format!("error: workout.log has invalid {wire}"));
            }
            if matches!(wire, "moving_s" | "heart_bpm") && (value < 1.0 || value.fract() != 0.0) {
                return Err(format!("error: workout.log has invalid {wire}"));
            }
            fields.insert(model, Val::Num(value.round() as i64));
        }
    }
    let row = Row {
        kind: Kind::Workout,
        id: id.to_owned(),
        name: title.to_owned(),
        date: Some(date),
        fields,
        trashed: false,
        created: now.to_owned(),
        updated: now.to_owned(),
        extra: BTreeMap::new(),
    };
    world.rows.insert(row.key(), row);
    for person in people {
        world.edges.push(Edge {
            from: (Kind::Workout, id.to_owned()),
            to: (Kind::Person, person),
            via: crate::native::meta::Via::With,
        });
    }
    Ok(ok(json!({"id":id,"workout_id":id})))
}

fn measurement_key(input: &Value) -> Result<(String, String), String> {
    let (day, metric) = match (
        input.get("day").and_then(Value::as_str),
        input.get("metric").and_then(Value::as_str),
    ) {
        (Some(day), Some(metric)) => (day.to_owned(), metric.to_owned()),
        _ => input
            .get("id")
            .and_then(Value::as_str)
            .and_then(|id| id.split_once(':'))
            .map(|(day, metric)| (day.to_owned(), metric.to_owned()))
            .ok_or_else(|| "error: measurement requires a day and metric".to_owned())?,
    };
    if crate::native::world::parse_day(&day).is_none() {
        return Err(format!("error: `{day}` is not a canonical calendar day"));
    }
    let field = Kind::DailyFigure.spec().field("metric");
    let metric = field
        .and_then(|field| {
            field
                .vault_value(&metric)
                .or_else(|| field.model_value(&metric))
        })
        .ok_or_else(|| format!("error: `{metric}` is not a daily metric"))?
        .to_owned();
    if metric == "weight_kg" {
        return Err("error: weight_kg is a reading, not a daily total".to_owned());
    }
    Ok((day, metric))
}

fn measurement_state(row: Option<&Row>) -> Value {
    let Some(row) = row else {
        return Value::Null;
    };
    let value = row
        .extra
        .get(RAW_VALUE)
        .and_then(|value| value.parse::<f64>().ok())
        .or_else(|| row.fields.get("value").and_then(number));
    let stated = row
        .extra
        .get(STATED_VALUE)
        .and_then(|value| value.parse::<f64>().ok());
    let origin = row.extra.get(ORIGIN_ID).cloned();
    json!({"value":value,"stated":stated,"origin_id":origin})
}

fn number(value: &Val) -> Option<f64> {
    match value {
        Val::Num(value) => Some(*value as f64),
        _ => None,
    }
}

fn ok(output: Value) -> Ran {
    Ran {
        ok: true,
        output,
        reason: None,
        predicate: None,
        inverse: None,
    }
}
