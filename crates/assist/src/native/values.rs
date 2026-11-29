//! VALUES (SPEC §4.3): `count · sum · avg · min · max`, one number per
//! currency, one number per group value when `group` is given: a field of the kind, or a period
//! of its date (`day · week · month · year`).

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::native::render;
use crate::native::world::{Row, Val, World, units};

#[derive(Clone, Copy)]
enum Number {
    Integer(i64),
    Real(f64),
}

fn zero(value: Number) -> Number {
    match value {
        Number::Integer(_) => Number::Integer(0),
        Number::Real(_) => Number::Real(0.0),
    }
}

fn add(left: Number, right: Number) -> Result<Number, String> {
    match (left, right) {
        (Number::Integer(left), Number::Integer(right)) => left
            .checked_add(right)
            .map(Number::Integer)
            .ok_or_else(|| "error: the integer sum exceeds its supported range.".to_owned()),
        (Number::Real(left), Number::Real(right)) => {
            let sum = left + right;
            sum.is_finite()
                .then_some(Number::Real(sum))
                .ok_or_else(|| "error: the numeric sum exceeds its supported range.".to_owned())
        }
        _ => {
            Err("error: values in one numeric field have inconsistent representations.".to_owned())
        }
    }
}

type Bucket = BTreeMap<Option<String>, Number>;

fn machine_values(bucket: &Bucket) -> Value {
    Value::Array(
        bucket
            .iter()
            .map(|(currency, value)| match (currency, value) {
                (Some(currency), Number::Integer(value)) => {
                    json!({"amount": units(*value, currency), "unit": currency})
                }
                (None, Number::Integer(value)) => json!({"amount": value, "unit": null}),
                (None, Number::Real(value)) => json!({"amount": value, "unit": null}),
                (Some(currency), Number::Real(value)) => {
                    json!({"amount": value, "unit": currency})
                }
            })
            .collect(),
    )
}

fn text_values(bucket: &Bucket) -> String {
    bucket
        .iter()
        .map(|(currency, value)| match (currency, value) {
            (Some(currency), Number::Integer(value)) => {
                render::amounts(&[(*value, Some(currency.clone()))])
            }
            (None, Number::Integer(value)) => value.to_string(),
            (None, Number::Real(value)) => value.to_string(),
            (Some(_), Number::Real(value)) => value.to_string(),
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

fn number_of(row: &Row, field: &str) -> Option<(Number, Option<String>)> {
    match row.field(field)? {
        Val::Num(value) => Some((Number::Integer(*value), None)),
        Val::Real(value) => value
            .parse::<f64>()
            .ok()
            .filter(|value| value.is_finite())
            .map(|value| (Number::Real(value), None)),
        Val::Money(minor, currency) => Some((Number::Integer(*minor), Some(currency.clone()))),
        _ => None,
    }
}

/// The periods a `group` may name besides a field: the buckets of the kind's own date.
pub const PERIODS: [&str; 4] = ["day", "week", "month", "year"];

fn fold_rows(op: &str, field: Option<&str>, rows: &[&Row]) -> Result<Bucket, String> {
    let mut bucket: Bucket = BTreeMap::new();
    if op == "count" {
        bucket.insert(
            None,
            Number::Integer(i64::try_from(rows.len()).unwrap_or(i64::MAX)),
        );
        return Ok(bucket);
    }
    let Some(field) = field else {
        return Ok(bucket);
    };
    if op == "avg" {
        // the mean of each currency's rows, rounded to the unit the value is kept in
        enum Total {
            Integer(i128, i64),
            Real(f64, i64),
        }
        let mut totals: BTreeMap<Option<String>, Total> = BTreeMap::new();
        for row in rows {
            if let Some((value, currency)) = number_of(row, field) {
                match totals.entry(currency).or_insert_with(|| match value {
                    Number::Integer(_) => Total::Integer(0, 0),
                    Number::Real(_) => Total::Real(0.0, 0),
                }) {
                    Total::Integer(sum, count) => match value {
                        Number::Integer(value) => {
                            *sum += i128::from(value);
                            *count += 1;
                        }
                        Number::Real(_) => return Err(
                            "error: values in one numeric field have inconsistent representations."
                                .to_owned(),
                        ),
                    },
                    Total::Real(sum, count) => match value {
                        Number::Real(value) => {
                            *sum += value;
                            if !sum.is_finite() {
                                return Err(
                                    "error: the numeric average exceeds its supported range."
                                        .to_owned(),
                                );
                            }
                            *count += 1;
                        }
                        Number::Integer(_) => return Err(
                            "error: values in one numeric field have inconsistent representations."
                                .to_owned(),
                        ),
                    },
                }
            }
        }
        for (currency, total) in totals {
            let average = match total {
                Total::Integer(sum, count) => {
                    let rounded = (sum + i128::from(count / 2)).div_euclid(i128::from(count));
                    Number::Integer(i64::try_from(rounded).map_err(|_| {
                        "error: the integer average exceeds its supported range.".to_owned()
                    })?)
                }
                Total::Real(sum, count) => {
                    let average = sum / count as f64;
                    if !average.is_finite() {
                        return Err(
                            "error: the numeric average exceeds its supported range.".to_owned()
                        );
                    }
                    Number::Real(average)
                }
            };
            bucket.insert(currency, average);
        }
        return Ok(bucket);
    }
    for row in rows {
        let Some((value, currency)) = number_of(row, field) else {
            continue;
        };
        let slot = bucket
            .entry(currency)
            .or_insert(if op == "sum" { zero(value) } else { value });
        *slot = match (*slot, value) {
            (Number::Integer(left), Number::Integer(right)) => match op {
                "min" => Number::Integer(left.min(right)),
                "max" => Number::Integer(left.max(right)),
                _ => add(Number::Integer(left), Number::Integer(right))?,
            },
            (Number::Real(left), Number::Real(right)) => match op {
                "min" => Number::Real(left.min(right)),
                "max" => Number::Real(left.max(right)),
                _ => add(Number::Real(left), Number::Real(right))?,
            },
            _ => {
                return Err(
                    "error: values in one numeric field have inconsistent representations."
                        .to_owned(),
                );
            }
        };
    }
    if op == "sum" && bucket.is_empty() {
        bucket.insert(None, Number::Integer(0));
    }
    Ok(bucket)
}

fn period_label(row: &Row, period: &str) -> String {
    let Some(stamp) = row.date else {
        return "none".to_owned();
    };
    let date = stamp.date;
    match period {
        "day" => date.to_string(),
        "week" => {
            let week = date.iso_week_date();
            format!("{}-W{:02}", week.year(), week.week())
        }
        "month" => format!("{}-{:02}", date.year(), date.month()),
        _ => date.year().to_string(),
    }
}

fn group_label(row: &Row, group: &str) -> String {
    if PERIODS.contains(&group) && row.kind.spec().field(group).is_none() {
        return period_label(row, group);
    }
    match row.field(group) {
        None => "none".to_owned(),
        Some(Val::Text(text)) => text.clone(),
        Some(other) => other.show(row.kind.spec().field(group)),
    }
}

/// A count the store gave, in the shape [`fold`] gives one (#1188, C3).
#[must_use]
pub fn counted(total: i64) -> ((String, String), Value) {
    let bucket: Bucket = BTreeMap::from([(None, Number::Integer(total))]);
    (
        (text_values(&bucket), String::new()),
        json!({"op": "count", "field": Value::Null, "values": machine_values(&bucket)}),
    )
}

/// `count`, `sum`, `avg`, `min`, `max`, optionally one per group value.
pub fn fold(
    op: &str,
    field: Option<&str>,
    group: Option<&str>,
    rows: &[Row],
    _world: &World,
) -> Result<((String, String), Value), String> {
    let refs: Vec<&Row> = rows.iter().collect();
    match group {
        None => {
            let bucket = fold_rows(op, field, &refs)?;
            Ok((
                (text_values(&bucket), String::new()),
                json!({"op": op, "field": field, "values": machine_values(&bucket)}),
            ))
        }
        Some(group) => {
            let mut groups: BTreeMap<String, Vec<&Row>> = BTreeMap::new();
            for row in &refs {
                groups.entry(group_label(row, group)).or_default().push(row);
            }
            let mut texts = Vec::new();
            let mut machine = Vec::new();
            for (label, members) in &groups {
                let bucket = fold_rows(op, field, members)?;
                texts.push(format!("{label} {}", text_values(&bucket)));
                machine.push(json!({"key": label, "values": machine_values(&bucket)}));
            }
            Ok((
                (texts.join(" · "), String::new()),
                json!({"op": op, "field": field, "group": group, "groups": machine}),
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::meta::Kind;
    use std::collections::BTreeMap;

    fn rule(id: &str, position: &str) -> Row {
        Row {
            kind: Kind::Rule,
            id: id.to_owned(),
            name: format!("rule {id}"),
            date: None,
            fields: BTreeMap::from([("position", Val::Real(position.to_owned()))]),
            trashed: false,
            created: String::new(),
            updated: String::new(),
            extra: BTreeMap::new(),
        }
    }

    fn rule_number(id: &str, value: Val) -> Row {
        Row {
            fields: BTreeMap::from([("position", value)]),
            ..rule(id, "0")
        }
    }

    #[test]
    fn fractional_real_fields_participate_in_values_without_money_conversion() {
        let rows = vec![rule("a", "2.5"), rule("b", "3.25")];
        let world = World::default();
        for (op, expected) in [("sum", 5.75), ("avg", 2.875), ("min", 2.5), ("max", 3.25)] {
            let ((text, _), machine) = fold(op, Some("position"), None, &rows, &world).unwrap();
            assert_eq!(text.parse::<f64>().unwrap(), expected, "{op}");
            assert_eq!(
                machine["values"][0]["amount"].as_f64(),
                Some(expected),
                "{op}: {machine}"
            );
            assert!(machine["values"][0]["unit"].is_null());
        }
    }

    #[test]
    fn numeric_aggregates_refuse_overflow_instead_of_emitting_a_fake_value() {
        let world = World::default();
        for (op, rows) in [
            ("sum", vec![rule("a", "1e308"), rule("b", "1e308")]),
            (
                "sum",
                vec![
                    rule_number("a", Val::Num(i64::MAX)),
                    rule_number("b", Val::Num(1)),
                ],
            ),
        ] {
            let error = fold(op, Some("position"), None, &rows, &world)
                .expect_err("overflow must not look like a valid numeric answer");
            assert!(error.contains("exceeds its supported range"), "{error}");
        }
    }
}
