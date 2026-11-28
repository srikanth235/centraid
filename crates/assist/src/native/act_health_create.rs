//! Typed create inputs for the Health rows that have non-name fields.
//!
//! The general entity creator only knows how to forward a title. These two actions need
//! structured fields to preserve the member's stated measurement/workout.

use serde_json::{Map, Value, json};

fn required_text<'a>(value: Option<&'a Value>, field: &str) -> Result<&'a str, String> {
    value
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .ok_or_else(|| format!("error: create requires {field}."))
}

fn finite_number(value: &Value, field: &str) -> Result<(), String> {
    let number = value
        .as_f64()
        .filter(|number| number.is_finite())
        .ok_or_else(|| format!("error: {field} must be a finite number."))?;
    if number < 0.0 {
        return Err(format!("error: {field} cannot be negative."));
    }
    Ok(())
}

pub(crate) fn daily_figure(
    id: &str,
    metric: &str,
    day: &str,
    value: &Value,
    person_id: Option<&str>,
) -> Result<Value, String> {
    if id.trim().is_empty() {
        return Err("error: daily figure needs a minted id.".to_owned());
    }
    if metric.trim().is_empty() {
        return Err("error: daily figure needs a metric.".to_owned());
    }
    let parsed_day = day
        .parse::<jiff::civil::Date>()
        .map_err(|_| "error: daily figure needs a valid ISO day.".to_owned())?;
    if parsed_day.to_string() != day {
        return Err("error: daily figure needs a canonical ISO day.".to_owned());
    }
    finite_number(value, "measurement value")?;
    let mut input = json!({
        "id": id,
        "metric": metric,
        "day": day,
        "value": value,
    });
    if let Some(person_id) = person_id.filter(|person| !person.trim().is_empty()) {
        input["person_id"] = json!(person_id);
    }
    Ok(input)
}

pub(crate) fn workout(
    id: &str,
    title: &str,
    starts: &str,
    args: &Map<String, Value>,
) -> Result<Value, String> {
    if id.trim().is_empty() {
        return Err("error: workout needs a minted id.".to_owned());
    }
    if title.trim().is_empty() {
        return Err("error: workout needs a title.".to_owned());
    }
    if starts.trim().is_empty() {
        return Err("error: workout needs a start time.".to_owned());
    }
    let mut input = json!({"id": id, "title": title, "starts": starts});
    for field in ["type", "ends", "place_id", "notes", "recorded_by"] {
        if let Some(value) = args.get(field) {
            let text = required_text(Some(value), field)?;
            input[field] = json!(text);
        }
    }
    for field in ["moving_s", "heart_bpm"] {
        if let Some(value) = args.get(field) {
            let number = value
                .as_i64()
                .filter(|number| *number > 0)
                .ok_or_else(|| format!("error: {field} must be a positive whole number."))?;
            input[field] = json!(number);
        }
    }
    for field in ["distance_m", "energy_kcal", "climb_m"] {
        if let Some(value) = args.get(field) {
            finite_number(value, field)?;
            input[field] = value.clone();
        }
    }
    if let Some(value) = args.get("with") {
        let people = value
            .as_array()
            .filter(|people| people.len() <= 50)
            .ok_or_else(|| "error: workout with must be a list of at most 50 people.".to_owned())?;
        if people.iter().any(|person| {
            person
                .as_str()
                .is_none_or(|person| person.trim().is_empty())
        }) {
            return Err("error: workout with contains an invalid person id.".to_owned());
        }
        input["with"] = Value::Array(people.clone());
    }
    Ok(input)
}

#[cfg(test)]
mod tests {
    use super::{daily_figure, workout};
    use serde_json::{Map, json};

    #[test]
    fn daily_figure_preserves_metric_day_value_and_owner() {
        let input = daily_figure(
            "minted",
            "steps",
            "2026-11-27",
            &json!(8412),
            Some("member"),
        )
        .unwrap();
        assert_eq!(input["id"], "minted");
        assert_eq!(input["metric"], "steps");
        assert_eq!(input["day"], "2026-11-27");
        assert_eq!(input["value"], 8412);
        assert_eq!(input["person_id"], "member");
    }

    #[test]
    fn daily_figure_rejects_nonfinite_negative_and_noncanonical_values() {
        assert!(daily_figure("id", "steps", "2026-11-27", &json!(-1), None).is_err());
        assert!(daily_figure("id", "steps", "2026-11-27", &json!(f64::NAN), None).is_err());
        assert!(daily_figure("id", "steps", "2026-2-7", &json!(1), None).is_err());
    }

    #[test]
    fn workout_forwards_only_documented_typed_fields() {
        let args = Map::from_iter([
            ("type".into(), json!("run")),
            ("moving_s".into(), json!(1800)),
            ("distance_m".into(), json!(4200.5)),
            ("with".into(), json!(["person-1"])),
        ]);
        let input = workout("minted", "Walk", "2026-11-27T09:30:00Z", &args).unwrap();
        assert_eq!(input["moving_s"], 1800);
        assert_eq!(input["distance_m"], 4200.5);
        assert_eq!(input["with"][0], "person-1");
        assert!(input.get("unrecognized").is_none());
    }

    #[test]
    fn workout_rejects_invalid_numeric_and_relation_fields() {
        let args = Map::from_iter([("moving_s".into(), json!(0))]);
        assert!(workout("id", "Walk", "now", &args).is_err());
        let args = Map::from_iter([("with".into(), json!([""]))]);
        assert!(workout("id", "Walk", "now", &args).is_err());
    }
}
