//! Shadow projection for the guarded internal history restore used by Health Undo.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::native::door::Ran;
use crate::native::meta::Kind;
use crate::native::world::{Row, Val, World};

pub(crate) fn apply(world: &mut World, input: &Value) -> Result<Ran, String> {
    let measurements = input
        .get("measurements")
        .and_then(Value::as_array)
        .ok_or_else(|| "error: history.restore_many needs a measurements array".to_owned())?;
    if input.as_object().is_none_or(|object| object.len() != 1)
        || measurements.is_empty()
        || measurements.len() > 50
    {
        return Err("error: history.restore_many has an unsupported or unbounded shape".to_owned());
    }

    let mut replacements = Vec::with_capacity(measurements.len());
    for measurement in measurements {
        let person = measurement
            .get("person_id")
            .and_then(Value::as_str)
            .ok_or_else(|| "error: measurement restore needs person_id".to_owned())?;
        if person != world.me {
            return Err(
                "error: measurement restore is outside the current member's World".to_owned(),
            );
        }
        let day = measurement
            .get("day")
            .and_then(Value::as_str)
            .ok_or_else(|| "error: measurement restore needs day".to_owned())?;
        let metric = measurement
            .get("metric")
            .and_then(Value::as_str)
            .ok_or_else(|| "error: measurement restore needs metric".to_owned())?;
        let key = (Kind::DailyFigure, format!("{day}:{metric}"));
        let expected = measurement
            .get("expected_current")
            .ok_or_else(|| "error: measurement restore needs expected_current state".to_owned())?;
        // A targeted Health row outside the ordinary rolling window may be absent after a
        // reload. Use the guarded receipt as a temporary comparison value, then mutate World
        // only after every entry has validated successfully.
        let hydrated;
        let current = if let Some(current) = world.rows.get(&key) {
            Some(current)
        } else {
            hydrated = row_from_state(day, metric, expected)?;
            hydrated.as_ref()
        };
        let actual = state(current);
        if expected != &actual {
            return Err(format!(
                "error: measurement {day}:{metric} changed since the Undo was planned (expected {}, found {})",
                expected, actual
            ));
        }
        let restore = measurement
            .get("restore")
            .ok_or_else(|| "error: measurement restore needs restore state".to_owned())?;
        replacements.push((
            key,
            day.to_owned(),
            metric.to_owned(),
            row_from_state(day, metric, restore)?,
        ));
    }

    for (key, _, _, _) in &replacements {
        world.rows.remove(key);
    }
    for (key, _, _, row) in &replacements {
        if let Some(row) = row {
            world.rows.insert(key.clone(), row.clone());
        }
    }
    Ok(Ran {
        ok: true,
        output: json!({"restored": replacements.len()}),
        reason: None,
        predicate: None,
        inverse: None,
    })
}

fn state(row: Option<&Row>) -> Value {
    let Some(row) = row else {
        return Value::Null;
    };
    let raw = row
        .extra
        .get("measurement_raw_value")
        .and_then(|value| value.parse::<f64>().ok())
        .or_else(|| {
            row.fields.get("value").and_then(|value| match value {
                Val::Num(value) => Some(*value as f64),
                _ => None,
            })
        });
    json!({
        "value": raw,
        "stated": row.extra.get("measurement_stated_value").and_then(|value| value.parse::<f64>().ok()),
        "origin_id": row.extra.get("measurement_origin_id").filter(|value| !value.is_empty()),
    })
}

fn row_from_state(day: &str, metric: &str, state: &Value) -> Result<Option<Row>, String> {
    if state.is_null() {
        return Ok(None);
    }
    let value = state
        .get("value")
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite())
        .ok_or_else(|| "error: measurement restore value must be finite".to_owned())?;
    let stated = match state.get("stated") {
        None | Some(Value::Null) => None,
        Some(value) => Some(
            value
                .as_f64()
                .filter(|value| value.is_finite())
                .ok_or_else(|| {
                    "error: measurement restore stated value must be finite".to_owned()
                })?,
        ),
    };
    let origin = match state.get("origin_id") {
        None | Some(Value::Null) => None,
        Some(value) => Some(
            value
                .as_str()
                .filter(|value| !value.is_empty())
                .ok_or_else(|| "error: measurement restore origin must be text or null".to_owned())?
                .to_owned(),
        ),
    };
    let metric_name = Kind::DailyFigure
        .spec()
        .field("metric")
        .and_then(|field| field.model_value(metric))
        .ok_or_else(|| format!("error: `{metric}` is not a daily metric"))?;
    let mut extra = BTreeMap::from([("measurement_raw_value", value.to_string())]);
    if let Some(stated) = stated {
        extra.insert("measurement_stated_value", stated.to_string());
    }
    if let Some(origin) = origin {
        extra.insert("measurement_origin_id", origin);
    }
    let fields = BTreeMap::from([
        ("metric", Val::Enum(metric_name)),
        ("value", Val::Num(value.round() as i64)),
    ]);
    Ok(Some(Row {
        kind: Kind::DailyFigure,
        id: format!("{day}:{metric}"),
        name: metric_name.to_owned(),
        date: crate::native::world::parse_day(day),
        fields,
        trashed: false,
        created: String::new(),
        updated: String::new(),
        extra,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejected_multi_measurement_restore_does_not_mutate_world() {
        let mut world = World {
            me: "member".to_owned(),
            ..World::default()
        };
        let before = world.rows.clone();
        let result = apply(
            &mut world,
            &json!({
                "measurements": [
                    {
                        "person_id":"member", "day":"2019-04-07", "metric":"steps",
                        "expected_current":{"value":500.0,"stated":null,"origin_id":null},
                        "restore":null
                    },
                    {
                        "person_id":"member", "day":"2019-04-08", "metric":"steps",
                        "expected_current":null,
                        "restore":{"value":"not-a-number"}
                    }
                ]
            }),
        );
        assert!(result.is_err());
        assert_eq!(world.rows, before);
    }
}
