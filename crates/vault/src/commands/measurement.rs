//! Daily totals and dispatch to timed readings (F1): steps, sleep, energy, exercise minutes, resting,
//! lowest and highest heart rate. One figure per person, day and metric; **a day's total is not an
//! item** (no trash, no title, no earlier versions), a correction overwrites it, and `origin_id`
//! says which health store it came from (NULL: typed by hand).
//!
//! **Health holds daily totals and discrete readings and no raw sensor stream.** A heart rate
//! sampled every few seconds is never stored row by row: the phone sums it to that day's figures
//! and sends those ([`record`]); a batch that names one `(day, metric)` twice is refused, so a
//! series has nowhere to go. A thing measured at a moment (weight, blood pressure) is a
//! [`reading`](super::reading), an entity of its own.
//!
//! **What a metric is comes from the file, not from this crate**: `health_metric` says its
//! `cadence` (a `total` is a figure here, a `reading` is an entity), whether a reading has a second
//! figure and the unit it is kept in. No list of metrics, and no match on one, decides a shape here;
//! the table's own key refuses a metric that is not a daily total.

use std::collections::BTreeSet;

use rusqlite::OptionalExtension;
use serde_json::{Value as Json, json};

use crate::commands::follow::write_day_totals;
use crate::commands::{
    CommandCondition, CommandCtx, CommandDefinition, Idempotency, origin_cursor,
};
use crate::error::{Result, VaultError};
use crate::history::Actor;

/// The most `(day, metric)` values one command carries. A year of the seven metrics is 2,555, and
/// the first connect backfills one year (owner answer 3).
pub const RECORD_MAX: usize = 4_000;

/// The most days a trend read holds (a bit over a year of days).
pub const TREND_LIMIT: i64 = 400;

// ---------------------------------------------------------------------------------------------
// the member's units
// ---------------------------------------------------------------------------------------------

/// The units a member reads figures in. The vault keeps every figure in the unit its metric is
/// kept in (`health_metric.unit`: kilograms, degrees Celsius, metres); a read formats it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Units {
    #[default]
    Metric,
    Imperial,
}

impl Units {
    /// A figure kept in `unit`, spelled in this system: `72.4 kg` reads `159.6 lb` in imperial,
    /// `36.6 degC` reads `97.9 °F`. A unit with no other spelling (a count, minutes, a pressure)
    /// is written as it is kept. Keyed by the unit, never by the metric.
    #[must_use]
    pub fn show(self, unit: &str, value: f64, value2: Option<f64>) -> String {
        let (value, value2, unit) = match (self, unit) {
            (Self::Imperial, "kg") => (value * 2.204_622_621_8, None, "lb"),
            (Self::Imperial, "degC") => (value * 9.0 / 5.0 + 32.0, None, "°F"),
            (Self::Metric, "degC") => (value, None, "°C"),
            (Self::Imperial, "mmol/L") => (value * 18.0182, None, "mg/dL"),
            (Self::Imperial, "m") => (value * 3.280_839_895, None, "ft"),
            (_, other) => (value, value2, other),
        };
        let figure = value2.map_or_else(
            || number(value),
            |second| format!("{}/{}", number(value), number(second)),
        );
        match unit {
            "count" => figure,
            unit => format!("{figure} {unit}"),
        }
    }

    /// A distance kept in metres: kilometres or miles, to a tenth.
    #[must_use]
    pub fn distance(self, metres: f64) -> String {
        match self {
            Self::Metric if metres < 1_000.0 => format!("{} m", number(metres)),
            Self::Metric => format!("{} km", number(metres / 1_000.0)),
            Self::Imperial => format!("{} mi", number(metres / 1_609.344)),
        }
    }
}

/// A figure spelled to one decimal, the way a screen reads it: `72.0` is `72`, `72.45` is `72.5`.
fn number(value: f64) -> String {
    let text = format!("{value:.1}");
    text.strip_suffix(".0").map_or(text.clone(), str::to_owned)
}

// ---------------------------------------------------------------------------------------------
// the metrics the file knows
// ---------------------------------------------------------------------------------------------

pub(super) struct Metric {
    pub(super) timed: bool,
    has_value2: bool,
    min: Option<f64>,
    max: Option<f64>,
}

impl Metric {
    pub(super) fn refusal(&self, code: &str, value: Option<f64>, second: bool) -> Option<String> {
        if value.is_some_and(|v| {
            self.min.is_some_and(|min| v < min) || self.max.is_some_and(|max| v > max)
        }) {
            return Some(
                "That number looks too high or too low. Check it and try again.".to_owned(),
            );
        }
        (second != self.has_value2).then(|| {
            if self.has_value2 {
                "Enter both numbers.".to_owned()
            } else {
                format!("A `{code}` measurement has one figure.")
            }
        })
    }
}

pub(super) fn metric_row(connection: &rusqlite::Connection, code: &str) -> Result<Option<Metric>> {
    Ok(connection
        .query_row(
            "SELECT cadence = 'reading', has_value2, min_value, max_value FROM health_metric WHERE code = ?1",
            [code],
            |row| Ok(Metric {
                timed: row.get(0)?,
                has_value2: row.get(1)?,
                min: row.get(2)?,
                max: row.get(3)?,
            }),
        )
        .optional()?)
}

/// A sentence when `code` is not a metric whose figure arrives as a daily total.
pub(super) fn total_refusal(
    connection: &rusqlite::Connection,
    code: &str,
    value: Option<f64>,
) -> Result<Option<String>> {
    Ok(match metric_row(connection, code)? {
        None => Some(format!("`{code}` is not a figure Health keeps.")),
        Some(metric) if metric.timed => Some(format!(
            "`{code}` is a timed measurement. Use its sample ID to change it."
        )),
        Some(metric) => metric.refusal(code, value, false),
    })
}

/// Whether `text` is a calendar day.
pub(super) fn is_day(connection: &rusqlite::Connection, text: &str) -> Result<bool> {
    Ok(connection.query_row("SELECT date(?1) IS ?1", [text], |row| row.get(0))?)
}

/// A live person (a person row that is not in the trash).
pub(super) fn is_live_person(connection: &rusqlite::Connection, id: &str) -> Result<bool> {
    let Some(id_bytes) = crate::id::try_parse_id_bytes(id) else {
        return Ok(false);
    };
    Ok(connection
        .query_row(
            "SELECT 1 FROM entity WHERE id = ?1 AND kind = 'person' AND deleted_at IS NULL",
            [id_bytes],
            |_| Ok(true),
        )
        .optional()?
        .unwrap_or(false))
}

/// The subject a command is about: the person it names, else the vault's owner.
pub(super) fn subject(ctx: &CommandCtx<'_, '_>) -> Result<String> {
    Ok(match ctx.optional_str("person_id") {
        Some(person) => person.to_owned(),
        None => ctx
            .connection()
            .query_row("SELECT self_id FROM vault", [], |row| {
                crate::id::get_id(row, 0)
            })?,
    })
}

// ---------------------------------------------------------------------------------------------
// written by a health store
// ---------------------------------------------------------------------------------------------

type Day = (String, String, f64);

fn days_of(ctx: &CommandCtx<'_, '_>) -> Vec<Day> {
    ctx.input
        .get("days")
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            Some((
                entry.get("day")?.as_str()?.to_owned(),
                entry.get("metric")?.as_str()?.to_owned(),
                entry.get("value")?.as_f64()?,
            ))
        })
        .collect()
}

fn origin_input<'a>(ctx: &'a CommandCtx<'_, '_>, key: &str) -> Option<&'a str> {
    ctx.input
        .get("origin")
        .and_then(|origin| origin.get(key))
        .and_then(Json::as_str)
}

/// A sentence when the store the days come from is not a health store the member follows: one
/// that is stopped is followed again by a pass, not by a batch of totals.
fn origin_refusal(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let connection = ctx.connection();
    let (Some(system), Some(reference)) = (origin_input(ctx, "system"), origin_input(ctx, "ref"))
    else {
        return Ok(None);
    };
    let health: bool = connection.query_row(
        "SELECT EXISTS (SELECT 1 FROM source_shape WHERE system = ?1 AND entity_kind = 'reading')",
        [system],
        |row| row.get(0),
    )?;
    if !health {
        return Ok(Some(format!(
            "`{system}` is not a health store: it states no readings."
        )));
    }
    let retired: Option<bool> = connection
        .query_row(
            "SELECT retired_at IS NOT NULL FROM origin WHERE system = ?1 AND ref = ?2",
            [system, reference],
            |row| row.get(0),
        )
        .optional()?;
    Ok(match retired {
        Some(true) => Some("That health app isn’t connected now.".to_owned()),
        None if origin_input(ctx, "cursor").is_none() => {
            Some(format!("There is no store `{reference}`: follow it first."))
        }
        _ => None,
    })
}

fn pre_record(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let connection = ctx.connection();
    if origin_input(ctx, "cursor").is_some() && origin_input(ctx, "device_id").is_none() {
        return Ok(Some(
            "A `cursor` comes with the install that read it.".to_owned(),
        ));
    }
    if !is_live_person(connection, &subject(ctx)?)? {
        return Ok(Some("That person is no longer here.".to_owned()));
    }
    if let Some(sentence) = origin_refusal(ctx)? {
        return Ok(Some(sentence));
    }
    let mut seen = BTreeSet::new();
    for (day, metric, _) in days_of(ctx) {
        if !is_day(connection, &day)? {
            return Ok(Some("Enter a real date.".to_string()));
        }
        if let Some(sentence) = total_refusal(connection, &metric, None)? {
            return Ok(Some(sentence));
        }
        // THE RULE THAT KEEPS A SENSOR STREAM OUT: one figure per day and metric, so a series of
        // samples has no way in.
        if !seen.insert((day.clone(), metric.clone())) {
            return Ok(Some(format!(
                "`{metric}` is stated twice for {day}; a batch names each once, as that day's total."
            )));
        }
    }
    Ok(None)
}

#[derive(serde::Deserialize)]
struct DayInput {
    day: String,
    metric: String,
    value: f64,
}

#[derive(serde::Deserialize)]
struct OriginInput {
    system: String,
    #[serde(rename = "ref")]
    reference: String,
    device_id: Option<String>,
    cursor: Option<String>,
}

#[derive(serde::Deserialize)]
struct RecordInput {
    origin: OriginInput,
    person_id: Option<String>,
    days: Vec<DayInput>,
}

/// A health store's daily totals, one commit: the store's cursor (when it rides along), then each
/// day's figures through [`write_day_totals`]. Answers how many figures were written and how many
/// the vault already held.
fn record(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let input: RecordInput = ctx.parse_input()?;
    let connection = ctx.connection();
    if let Some(cursor) = input.origin.cursor.as_deref() {
        let device = input.origin.device_id.as_deref().unwrap_or_default();
        origin_cursor::advance(
            ctx,
            &input.origin.system,
            &input.origin.reference,
            device,
            cursor,
        )?;
    }
    let origin: String = connection
        .query_row(
            "SELECT id FROM origin WHERE system = ?1 AND ref = ?2",
            [&input.origin.system, &input.origin.reference],
            |row| crate::id::get_id(row, 0),
        )
        .optional()?
        .ok_or_else(|| VaultError::InvalidInput {
            name: "origin".to_owned(),
            detail: format!("there is no store `{}`", input.origin.reference),
        })?;
    // EVERY PASS IS THE STORE'S (B4), the totals of one included.
    ctx.tx.set_actor(Actor::Store {
        origin_id: origin.clone(),
    });
    let person = match input.person_id {
        Some(person) => person,
        None => subject(ctx)?,
    };
    let written = write_day_totals(
        connection,
        &origin,
        &person,
        input
            .days
            .iter()
            .map(|row| (row.day.as_str(), row.metric.as_str(), row.value)),
    )?;
    let unchanged = input.days.len() - written;
    if written > 0 {
        ctx.touch(&person)?;
    }
    Ok(json!({ "written": written, "unchanged": unchanged }))
}

// ---------------------------------------------------------------------------------------------
// written by hand
// ---------------------------------------------------------------------------------------------

fn pre_log(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let connection = ctx.connection();
    let code = ctx.required_str("metric")?;
    let Some(metric) = metric_row(connection, code)? else {
        return Ok(Some(format!("`{code}` is not a figure Health keeps.")));
    };
    let second = ctx
        .input
        .get("value2")
        .is_some_and(|value| !value.is_null());
    if let Some(reason) = metric.refusal(code, ctx.input["value"].as_f64(), second) {
        return Ok(Some(reason));
    }
    if metric.timed {
        if ctx.input.get("day").is_some()
            || ctx.input.get("day_edit").is_some()
            || ctx.input.get("at").is_none()
        {
            return Ok(Some("A reading needs a time instead of a day.".to_owned()));
        }
        return super::reading::pre_add(ctx);
    }
    if [
        "at",
        "id",
        "offset_min",
        "sleep_on",
        "value2",
        "context",
        "mentions",
    ]
    .iter()
    .any(|&field| ctx.input.get(field).is_some())
        || ctx.input.get("day").is_none()
    {
        return Ok(Some("A daily total takes a day and one value.".to_owned()));
    }
    pre_daily(ctx)
}

#[derive(serde::Deserialize)]
struct FigureEdit {
    metric: String,
    value: Option<f64>,
    expected_current: Option<MeasurementState>,
}

#[derive(Default, serde::Deserialize)]
struct DayEdit {
    expected_current: Option<MeasurementState>,
    #[serde(default)]
    others: Vec<FigureEdit>,
}

fn daily_edits(ctx: &CommandCtx<'_, '_>) -> Result<impl Iterator<Item = FigureEdit>> {
    let edit: DayEdit = ctx
        .input
        .get("day_edit")
        .map(super::health_log::parse)
        .transpose()?
        .unwrap_or_default();
    let first = FigureEdit {
        metric: ctx.required_str("metric")?.to_owned(),
        value: ctx
            .input
            .get("value")
            .map(|v| {
                v.as_f64().ok_or_else(|| VaultError::Invariant {
                    context: "a validated measurement needs a number".to_owned(),
                })
            })
            .transpose()?,
        expected_current: edit.expected_current,
    };
    Ok(std::iter::once(first).chain(edit.others))
}

fn pre_daily(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let day = ctx.required_str("day")?;
    let connection = ctx.connection();
    if !is_day(connection, day)? {
        return Ok(Some("Enter a real date.".to_string()));
    }
    let person = subject(ctx)?;
    if !is_live_person(connection, &person)? {
        return Ok(Some("That person is no longer here.".to_owned()));
    }
    let guarded = ctx.input.get("day_edit").is_some();
    if !guarded && ctx.input.get("value").is_some() {
        return Ok(None);
    }
    let id = crate::id::parse_id_bytes(&person)?;
    let mut seen = BTreeSet::new();
    for edit in daily_edits(ctx)? {
        if !seen.insert(edit.metric.clone()) {
            return Ok(Some("Enter each figure only once.".to_owned()));
        }
        if let Some(reason) = total_refusal(connection, &edit.metric, edit.value)? {
            return Ok(Some(reason));
        }
        let held = state(connection, &id, day, &edit.metric)?;
        if guarded
            && held != edit.expected_current
            && (edit.value.is_none() || held.as_ref().map(|row| row.value) != edit.value)
        {
            return Ok(Some(
                "These figures changed. Reopen the day to check them.".to_owned(),
            ));
        }
        if edit.value.is_none() && held.is_none() {
            return Ok(Some("Nothing is recorded for that day.".to_owned()));
        }
    }
    Ok(None)
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MeasurementState {
    pub value: f64,
    pub stated_value: Option<f64>,
    pub origin_id: Option<String>,
}

pub const STATE_SQL: &str = "SELECT value, stated_value, origin_id FROM measurement
      WHERE person_id = :person AND day = :day AND metric = :metric";

impl MeasurementState {
    pub fn of(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            value: row.get("value")?,
            stated_value: row.get("stated_value")?,
            origin_id: crate::id::get_opt_id_by_name(row, "origin_id")?,
        })
    }
}

pub(super) fn state(
    connection: &rusqlite::Connection,
    person: &[u8; 16],
    day: &str,
    metric: &str,
) -> Result<Option<MeasurementState>> {
    Ok(connection
        .prepare_cached(STATE_SQL)?
        .query_row(
            rusqlite::named_params! {":person":person, ":day":day, ":metric":metric},
            MeasurementState::of,
        )
        .optional()?)
}

pub(super) fn set_value(
    connection: &rusqlite::Connection,
    person: &[u8; 16],
    day: &str,
    metric: &str,
    value: Option<f64>,
) -> Result<()> {
    if let Some(value) = value {
        connection.execute(
            "INSERT INTO measurement (person_id, day, metric, value)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (person_id, day, metric) DO UPDATE SET value = excluded.value",
            rusqlite::params![person, day, metric, value],
        )?;
    } else {
        connection.execute(
            "DELETE FROM measurement WHERE person_id = ?1 AND day = ?2 AND metric = ?3 AND origin_id IS NULL",
            rusqlite::params![person, day, metric],
        )?;
    }
    Ok(())
}

fn change_daily(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let day = ctx.required_str("day")?;
    let metric = ctx.required_str("metric")?;
    let person = subject(ctx)?;
    let id = crate::id::parse_id_bytes(&person)?;
    let connection = ctx.connection();
    let mut output = json!({
        "day": day, "metric": metric, "changed": false,
        "measurement_undo": null
    });
    let mut receipts = Vec::new();
    for edit in daily_edits(ctx)? {
        let before = state(connection, &id, day, &edit.metric)?;
        let previous = before.as_ref().map(|row| row.value);
        if edit.metric == metric {
            output["replaced"] = json!(previous);
            if let Some(value) = edit.value {
                output["value"] = json!(value);
            }
        }
        let value = edit
            .value
            .or_else(|| before.as_ref().and_then(|row| row.stated_value));
        if previous == value {
            continue;
        }
        set_value(connection, &id, day, &edit.metric, value)?;
        receipts.push(json!({
            "metric": edit.metric,
            "expected_current": state(connection, &id, day, &edit.metric)?,
            "restore": before
        }));
    }
    let mut changes = receipts.into_iter();
    if let Some(mut receipt) = changes.next() {
        ctx.touch(&person)?;
        receipt["person_id"] = json!(person);
        receipt["day"] = json!(day);
        if !changes.as_slice().is_empty() {
            receipt["others"] = Json::Array(changes.collect());
        }
        output["measurement_undo"] = receipt;
        output["changed"] = json!(true);
    }
    Ok(output)
}

fn log(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    if ctx.input.get("at").is_some() {
        return super::reading::add(ctx);
    }
    change_daily(ctx)
}

// ---------------------------------------------------------------------------------------------
// reads
// ---------------------------------------------------------------------------------------------

/// One day's figure of a metric, as a trend draws it.
#[derive(Debug, Clone, PartialEq)]
pub struct Point {
    pub day: String,
    pub metric: String,
    pub value: f64,
    /// The figure spelled in the member's units.
    pub shown: String,
    /// The store it came from, none when it was typed by hand.
    pub origin_id: Option<String>,
    pub stated: Option<String>,
}

fn point(row: &rusqlite::Row<'_>, units: Units) -> rusqlite::Result<Point> {
    let state = MeasurementState::of(row)?;
    let unit: String = row.get("unit")?;
    Ok(Point {
        day: row.get("day")?,
        metric: row.get("metric")?,
        value: state.value,
        shown: units.show(&unit, state.value, None),
        origin_id: state.origin_id,
        stated: state
            .stated_value
            .filter(|v| *v != state.value)
            .map(|stated| units.show(&unit, stated, None)),
    })
}

/// One metric of one person across `[from, to]` (days), oldest first: a walk of
/// `measurement_by_metric` (or the key), stopping at the limit.
pub const TREND_SQL: &str = "SELECT m.day, m.metric, m.value, h.unit, m.origin_id, m.stated_value
       FROM measurement m JOIN health_metric h ON h.code = m.metric
      WHERE m.metric = ?1 AND m.person_id = ?2 AND m.day >= ?3 AND m.day <= ?4
      ORDER BY m.day
      LIMIT 400";

/// A metric's trend over days for one person (the owner when `person` is none): up to
/// [`TREND_LIMIT`] days, each formatted in `units`.
///
/// # Errors
///
/// A read the file refuses.
pub fn trend(
    connection: &rusqlite::Connection,
    person: &str,
    metric: &str,
    from: &str,
    to: &str,
    units: Units,
) -> Result<Vec<Point>> {
    let mut statement = connection.prepare_cached(TREND_SQL)?;
    let rows = statement
        .query_map(
            rusqlite::params![metric, crate::id::parse_id_bytes(person)?, from, to],
            |row| point(row, units),
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Every figure of one person's day (at most one per metric): a walk of the key's prefix.
pub const TOTALS_ON_SQL: &str =
    "SELECT m.day, m.metric, m.value, h.unit, m.origin_id, m.stated_value
       FROM measurement m JOIN health_metric h ON h.code = m.metric
      WHERE m.person_id = ?1 AND m.day = ?2
      ORDER BY m.metric";

/// A person's day: each metric's total, formatted in `units`.
///
/// # Errors
///
/// A read the file refuses.
pub fn totals_on(
    connection: &rusqlite::Connection,
    person: &str,
    day: &str,
    units: Units,
) -> Result<Vec<Point>> {
    let mut statement = connection.prepare_cached(TOTALS_ON_SQL)?;
    let rows = statement
        .query_map(
            rusqlite::params![crate::id::parse_id_bytes(person)?, day],
            |row| point(row, units),
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

macro_rules! state_schema {
    () => {
        r#"{
          "oneOf": [
            { "type": "null" },
            {
              "type": "object", "required": ["value", "stated_value", "origin_id"],
              "additionalProperties": false,
              "properties": {
                "value": { "type": "number", "minimum": 0 },
                "stated_value": { "type": ["number", "null"], "minimum": 0 },
                "origin_id": { "type": ["string", "null"], "minLength": 1 }
              }
            }
          ]
        }"#
    };
}
pub(super) use state_schema;

macro_rules! day_edit_property {
    () => {
        concat!(
            r#""day_edit": {
              "type":"object", "required":["expected_current"], "additionalProperties":false,
              "properties":{
                "expected_current":"#,
            state_schema!(),
            r#",
                "others":{
                  "type":"array", "maxItems":4,
                  "items":{
                    "type":"object", "required":["metric","value","expected_current"],
                    "additionalProperties":false,
                    "properties":{
                      "metric":{"type":"string","minLength":1},
                      "value":{"type":["number","null"],"minimum":0},
                      "expected_current":"#,
            state_schema!(),
            r#"
                    }
                  }
                }
              }
            }"#
        )
    };
}

#[must_use]
pub fn definitions() -> Vec<CommandDefinition> {
    const CLEAR: &[CommandCondition] = &[CommandCondition {
        predicate: "a_figure_the_member_or_a_store_holds",
        check: pre_daily,
    }];
    const LOG: &[CommandCondition] = &[CommandCondition {
        predicate: "a_measurement_matches_the_cadence_and_figures_of_its_metric",
        check: pre_log,
    }];
    const RECORD: &[CommandCondition] = &[CommandCondition {
        predicate: "days_are_calendar_days_of_daily_metrics_named_once",
        check: pre_record,
    }];
    vec![
        CommandDefinition::plain(
            "measurement.clear",
            "measurement",
            concat!(
                r#"{
          "type": "object",
          "required": ["day", "metric"],
          "additionalProperties": false,
          "properties": {
            "person_id": { "type": "string", "minLength": 1 },
            "day": { "type": "string", "pattern": "^[0-9]{4}-[0-9]{2}-[0-9]{2}$" },
            "metric": { "type": "string", "minLength": 1 },
            "#,
                day_edit_property!(),
                r#"
          }
        }"#
            ),
            Idempotency::Idempotent,
            CLEAR,
            change_daily,
        ),
        CommandDefinition::plain(
            "measurement.add",
            "measurement",
            concat!(
                r#"{
              "type": "object",
              "required": ["metric", "value"],
              "additionalProperties": false,
              "properties": {
                "id": { "type": "string", "minLength": 1 },
                "person_id": { "type": "string", "minLength": 1 },
                "metric": { "type": "string", "minLength": 1 },
                "day": { "type": "string", "pattern": "^[0-9]{4}-[0-9]{2}-[0-9]{2}$" },
                "at": { "type": "string", "minLength": 1 },
                "offset_min": { "type": ["integer", "null"], "minimum": -1080, "maximum": 1080 },
                "sleep_on": { "type": ["string", "null"], "pattern": "^[0-9]{4}-[0-9]{2}-[0-9]{2}$" },
                "value": { "type": "number" },
                "value2": { "type": ["number", "null"] },
                "context": { "type": "string", "minLength": 1 },
                "#,
                day_edit_property!(),
                ",",
                crate::commands::mention::pins_property!(),
                r#"
              }
            }"#
            ),
            Idempotency::Once,
            LOG,
            log,
        ),
        CommandDefinition::plain(
            "measurement.record",
            "measurement",
            r#"{
          "type": "object",
          "required": ["origin", "days"],
          "additionalProperties": false,
          "properties": {
            "person_id": { "type": "string", "minLength": 1 },
            "origin": {
              "type": "object",
              "required": ["system", "ref"],
              "additionalProperties": false,
              "properties": {
                "system": { "type": "string", "minLength": 1 },
                "ref": { "type": "string", "minLength": 1 },
                "device_id": { "type": "string", "minLength": 1,
                  "description": "The install that read the store; required with cursor." },
                "cursor": { "type": "string", "minLength": 1, "maxLength": 4096,
                  "description": "The store's cursor once these days are in: it moves in this commit." }
              }
            },
            "days": {
              "type": "array",
              "maxItems": 4000,
              "items": {
                "type": "object",
                "required": ["day", "metric", "value"],
                "additionalProperties": false,
                "properties": {
                  "day": { "type": "string", "pattern": "^[0-9]{4}-[0-9]{2}-[0-9]{2}$" },
                  "metric": { "type": "string", "minLength": 1 },
                  "value": { "type": "number", "minimum": 0 }
                }
              }
            }
          }
        }"#,
            Idempotency::Idempotent,
            RECORD,
            record,
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::{Units, number};

    #[test]
    fn figures_read_in_the_members_units() {
        assert_eq!(number(72.0), "72");
        assert_eq!(number(72.45), "72.5");
        assert_eq!(Units::Metric.show("kg", 72.4, None), "72.4 kg");
        assert_eq!(Units::Imperial.show("kg", 72.4, None), "159.6 lb");
        assert_eq!(Units::Metric.show("degC", 36.6, None), "36.6 °C");
        assert_eq!(Units::Imperial.show("degC", 36.6, None), "97.9 °F");
        assert_eq!(Units::Metric.show("mmol/L", 5.5, None), "5.5 mmol/L");
        assert_eq!(Units::Imperial.show("mmol/L", 5.5, None), "99.1 mg/dL");
        assert_eq!(Units::Metric.show("m", 100.0, None), "100 m");
        assert_eq!(Units::Imperial.show("m", 100.0, None), "328.1 ft");
        assert_eq!(
            Units::Imperial.show("mmHg", 120.0, Some(80.0)),
            "120/80 mmHg"
        );
        assert_eq!(Units::Metric.show("count", 8000.0, None), "8000");
        assert_eq!(Units::Metric.distance(5_300.0), "5.3 km");
        assert_eq!(Units::Metric.distance(800.0), "800 m");
        assert_eq!(Units::Imperial.distance(5_000.0), "3.1 mi");
    }
}
