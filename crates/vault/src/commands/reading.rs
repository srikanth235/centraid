//! `reading.*`: one measurement taken at a moment (F1): weight, blood pressure (with its second
//! figure), glucose, temperature. A reading is an ENTITY kind, so it has the trash, a restore,
//! Delete forever and earlier versions like a workout (the shared verbs: `entity.trash`,
//! `entity.restore`, `entity.purge`, `history.*`), and a followed one follows its phone store
//! through `source` like a workout does (`health` yields it): a member's edit of a followed
//! reading is kept and "Phone says X" stays readable.
//!
//! **Guards, so thousands of readings do not flood the vault** (F1). A reading's title is EMPTY
//! (the kind's `may_be_named` is 0, so the database refuses a title) and the read formats the
//! figure in the member's units ([`over_time`], [`latest`]); it is not a link end and not a
//! `[[title]]` target (`entity_kind.linkable` is 0), takes no tag (`edge_shape`), and is never
//! queued for search (the writer owes the index nothing for it); `value` may be negative (a
//! difference can be). A continuous series (a heart-rate sample every few seconds) is never a run
//! of readings: it arrives as that day's totals ([`measurement`](super::measurement)).
//!
//! Which metrics are readings, whether a metric carries a second figure and the unit it is kept in
//! come from `health_metric`; this module names none. A metric whose cadence is a daily total is
//! refused here with a sentence, and by the table's key.
//!
//! **What the file refuses too**: the metric must be a reading's, the second figure is present
//! exactly when the metric has one (`reading`'s composite key into `health_metric`), the person
//! must be a person, and the instant must be in the clock's one form.

use std::collections::BTreeMap;

use rusqlite::OptionalExtension;
use rusqlite::types::Value as Sql;
use serde_json::{Map, Value as Json};

use crate::commands::entity::{STALE_GUARD, lookup_live, with_rev};
use crate::commands::follow::{Gone, Match, OriginRow, SystemMap, canonical_instants};
use crate::commands::measurement::Units;
use crate::commands::{CommandCondition, CommandCtx, CommandDefinition, Idempotency};
use crate::error::{Result, VaultError};
use crate::model::Kind;

/// The most readings one read of a person's metric holds.
pub const OVER_TIME_LIMIT: i64 = 500;

/// The longest a reading's context may be: free words ("fasting", "after a meal").
pub const CONTEXT_MAX: usize = 120;

// ---------------------------------------------------------------------------------------------
// following the health store: the map
// ---------------------------------------------------------------------------------------------

/// What the health store states of a reading. The person is the vault's owner (a phone's health
/// store is the owner's), so the record states only the figure: its metric, its moment, its value
/// and second value, and its context.
pub const MAP: SystemMap = SystemMap {
    system: "health",
    command: "follow.health_readings",
    kind: Kind::Reading,
    claims: None,
    fields: &[
        "metric",
        "at",
        "offset_min",
        "sleep_on",
        "value",
        "value2",
        "context",
    ],
    fixed: &[],
    children: &[],
    match_on: &[Match::Column("metric"), Match::Second("at")],
    gone: Gone::Forget,
    window: Some("at"),
    defaults: owner_defaults,
    founds: None,
    shape,
    settle: nothing_to_settle,
    added: None,
};

fn owner_defaults(
    connection: &rusqlite::Connection,
    _: &OriginRow,
) -> Result<Vec<(&'static str, rusqlite::types::Value)>> {
    let owner: String = connection.query_row("SELECT self_id FROM vault", [], |row| {
        crate::id::get_id(row, 0)
    })?;
    Ok(vec![(
        "person_id",
        Sql::Blob(crate::id::parse_id_bytes(&owner)?.to_vec()),
    )])
}

fn nothing_to_settle(_: &CommandCtx<'_, '_>, _: &str) -> Result<()> {
    Ok(())
}

/// Read a store's record: a reading has no title (the row's is empty, whatever the store says), a
/// moment in the clock's one form and the figures it states.
fn shape(
    ctx: &CommandCtx<'_, '_>,
    fields: &mut Map<String, Json>,
) -> std::result::Result<(), String> {
    fields.remove("title");
    let metric = fields
        .get("metric")
        .and_then(Json::as_str)
        .ok_or("a reading states its metric")?
        .to_owned();
    if metric == super::water::MANUAL {
        return Err(
            "Report daily water totals from the phone instead of individual drinks.".to_owned(),
        );
    }
    if !fields.get("value").is_some_and(Json::is_number) {
        return Err("Enter a value.".to_owned());
    }
    if !fields.contains_key("at") {
        return Err("Choose when it was taken.".to_owned());
    }
    canonical_instants(fields, &["at"]);
    let connection = ctx.connection();
    let at = fields.get("at").and_then(Json::as_str).unwrap_or_default();
    let held: Option<String> = connection
        .query_row("SELECT strftime('%Y-%m-%dT%H:%M:%fZ', ?1)", [at], |row| {
            row.get(0)
        })
        .map_err(|error| error.to_string())?;
    if held.as_deref() != Some(at) {
        return Err(format!("`{at}` is not an instant"));
    }
    // A reading states the second figure exactly when its metric has one: a record that does not
    // say so is one the vault cannot keep.
    let second = fields.get("value2").is_some_and(|value| !value.is_null());
    if second && !fields.get("value2").is_some_and(Json::is_number) {
        return Err("Enter a number.".to_owned());
    }
    if let Some(reason) = metric_refusal(
        connection,
        &metric,
        fields.get("value").and_then(Json::as_f64),
        second,
    )
    .map_err(|error| error.to_string())?
    {
        return Err(reason);
    }
    // `null` and absent say the same thing of the second figure, context, offset, and sleep day.
    for name in ["value2", "context", "offset_min", "sleep_on"] {
        if fields.get(name).is_some_and(Json::is_null) {
            fields.remove(name);
        }
    }
    if let Some(offset) = fields.get("offset_min") {
        let Some(minutes) = offset.as_i64() else {
            return Err("`offset_min` must be an integer minute offset".to_owned());
        };
        if !(-1080..=1080).contains(&minutes) {
            return Err("`offset_min` must be between -1080 and 1080".to_owned());
        }
    }
    if let Some(day) = fields.get("sleep_on").and_then(Json::as_str) {
        let ok: bool = connection
            .query_row("SELECT date(?1) IS ?1", [day], |row| row.get(0))
            .unwrap_or(false);
        if !ok {
            return Err(format!("`{day}` is not a calendar day"));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// the metrics the file knows
// ---------------------------------------------------------------------------------------------

struct MetricRow {
    cadence: String,
    has_value2: bool,
    min: Option<f64>,
    max: Option<f64>,
}

fn metric_row(connection: &rusqlite::Connection, code: &str) -> Result<Option<MetricRow>> {
    Ok(connection
        .query_row(
            "SELECT cadence, has_value2, min_value, max_value FROM health_metric WHERE code = ?1",
            [code],
            |row| {
                Ok(MetricRow {
                    cadence: row.get(0)?,
                    has_value2: row.get(1)?,
                    min: row.get(2)?,
                    max: row.get(3)?,
                })
            },
        )
        .optional()?)
}

/// A sentence when `code` is not a metric a reading may be of, or its second figure is wrong.
pub(super) fn metric_refusal(
    connection: &rusqlite::Connection,
    code: &str,
    value: Option<f64>,
    value2: bool,
) -> Result<Option<String>> {
    let Some(row) = metric_row(connection, code)? else {
        return Ok(Some(format!("`{code}` is not a figure Health keeps.")));
    };
    if row.cadence != "reading" {
        return Ok(Some(format!(
            "`{code}` is a daily total, not a reading; set the day's figure instead."
        )));
    }
    if value
        .is_some_and(|v| row.min.is_some_and(|min| v < min) || row.max.is_some_and(|max| v > max))
    {
        return Ok(Some(
            "That number looks too high or too low. Check it and try again.".to_string(),
        ));
    }
    Ok((value2 != row.has_value2).then(|| {
        if row.has_value2 {
            "Enter both numbers.".to_string()
        } else {
            format!("A `{code}` reading has one figure.")
        }
    }))
}

fn instant(
    connection: &rusqlite::Connection,
    text: &str,
) -> Result<std::result::Result<String, String>> {
    let found: Option<String> =
        connection.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%fZ', ?1)", [text], |row| {
            row.get(0)
        })?;
    Ok(found.ok_or_else(|| format!("`{text}` is not a day or an instant.")))
}

fn context_refusal(ctx: &CommandCtx<'_, '_>) -> Option<String> {
    let context = ctx.optional_str("context")?;
    (context.chars().count() > CONTEXT_MAX).then(|| crate::error::TOO_LONG.to_owned())
}

// ---------------------------------------------------------------------------------------------
// a reading a member adds by hand
// ---------------------------------------------------------------------------------------------

fn subject(ctx: &CommandCtx<'_, '_>) -> Result<String> {
    Ok(match ctx.optional_str("person_id") {
        Some(person) => person.to_owned(),
        None => ctx
            .connection()
            .query_row("SELECT self_id FROM vault", [], |row| {
                crate::id::get_id(row, 0)
            })?,
    })
}

fn pre_add(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let connection = ctx.connection();
    let second = ctx
        .input
        .get("value2")
        .is_some_and(|value| !value.is_null());
    if let Some(sentence) = metric_refusal(
        connection,
        ctx.required_str("metric")?,
        ctx.input.get("value").and_then(Json::as_f64),
        second,
    )? {
        return Ok(Some(sentence));
    }
    if ctx.required_str("metric")? == super::water::MANUAL
        && let Some(reason) = super::water::invalid(ctx, true)?
    {
        return Ok(Some(reason));
    }
    match lookup_live(connection, &subject(ctx)?)? {
        Err(sentence) => return Ok(Some(sentence)),
        Ok(found) if found.kind != Kind::Person => {
            return Ok(Some(format!(
                "“{}” is a {}, not a person",
                found.title,
                found.kind.noun()
            )));
        }
        Ok(_) => {}
    }
    if let Err(sentence) = instant(connection, ctx.required_str("at")?)? {
        return Ok(Some(sentence));
    }
    if let Some(day) = ctx.optional_str("sleep_on") {
        let valid: bool = connection.query_row("SELECT date(?1) IS ?1", [day], |r| r.get(0))?;
        if !valid {
            return Ok(Some("Enter a real date.".to_string()));
        }
    }
    Ok(context_refusal(ctx))
}

#[derive(serde::Deserialize)]
struct AddReadingInput {
    id: Option<String>,
    person_id: Option<String>,
    metric: String,
    at: String,
    offset_min: Option<i64>,
    sleep_on: Option<String>,
    value: f64,
    value2: Option<f64>,
    context: Option<String>,
}

fn add(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let input: AddReadingInput = ctx.parse_input()?;
    let person = match input.person_id {
        Some(person) => person,
        None => subject(ctx)?,
    };
    let at = instant(ctx.connection(), &input.at)?.map_err(|detail| VaultError::InvalidInput {
        name: "at".to_owned(),
        detail,
    })?;
    let at_ms = crate::clock::parse_iso_ms(&at).ok_or_else(|| VaultError::InvalidInput {
        name: "at".to_owned(),
        detail: "not an ISO-8601 UTC instant".to_owned(),
    })?;
    // THE TITLE IS EMPTY: the screen formats the figure.
    let id = match input.id.as_deref() {
        Some(id) => {
            ctx.insert_entity_as(id, Kind::Reading, "")?;
            id.to_owned()
        }
        None => ctx.insert_entity(Kind::Reading, "")?,
    };
    ctx.connection().execute(
        "INSERT INTO reading (id, person_id, metric, at, offset_min, sleep_on, value, value2, context)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        rusqlite::params![
            crate::id::parse_id_bytes(&id)?,
            crate::id::parse_id_bytes(&person)?,
            input.metric,
            at_ms,
            input.offset_min,
            input
                .sleep_on
                .as_deref()
                .map(str::trim)
                .filter(|d| !d.is_empty()),
            input.value,
            input.value2,
            input
                .context
                .as_deref()
                .map(str::trim)
                .filter(|context| !context.is_empty()),
        ],
    )?;
    crate::commands::mention::stage_item_pins(ctx, &id, Kind::Reading)?;
    Ok(serde_json::json!({ "id": id, "reading_id": id }))
}

fn pre_edit(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let connection = ctx.connection();
    let id = ctx.required_str("id")?;
    match lookup_live(connection, id)? {
        Err(sentence) => return Ok(Some(sentence)),
        Ok(found) if found.kind != Kind::Reading => {
            return Ok(Some(format!(
                "That is a {}, not a reading.",
                found.kind.noun()
            )));
        }
        Ok(_) => {}
    }
    // NOTHING HERE REFUSES A FOLLOWED READING (L6): the merge keeps the member's figure.
    let (metric, second): (String, bool) = connection.query_row(
        "SELECT metric, value2 IS NOT NULL FROM reading WHERE id = ?1",
        [crate::id::parse_id_bytes(id)?],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    if metric == super::water::MANUAL
        && let Some(reason) = super::water::invalid(ctx, false)?
    {
        return Ok(Some(reason));
    }
    let second = match ctx.input.get("value2") {
        Some(value) => !value.is_null(),
        None => second,
    };
    if let Some(sentence) = metric_refusal(
        connection,
        &metric,
        ctx.input.get("value").and_then(Json::as_f64),
        second,
    )? {
        return Ok(Some(sentence));
    }
    if let Some(at) = ctx.optional_str("at")
        && let Err(sentence) = instant(connection, at)?
    {
        return Ok(Some(sentence));
    }
    if let Some(day) = ctx.optional_str("sleep_on") {
        let valid: bool = connection.query_row("SELECT date(?1) IS ?1", [day], |r| r.get(0))?;
        if !valid {
            return Ok(Some("Enter a real date.".to_string()));
        }
    }
    Ok(context_refusal(ctx))
}

#[derive(serde::Deserialize)]
struct EditReadingInput {
    id: String,
    at: Option<String>,
    #[serde(default, deserialize_with = "crate::commands::deserialize_patch")]
    offset_min: Option<Option<i64>>,
    #[serde(default, deserialize_with = "crate::commands::deserialize_patch")]
    sleep_on: Option<Option<String>>,
    value: Option<f64>,
    #[serde(default, deserialize_with = "crate::commands::deserialize_patch")]
    value2: Option<Option<f64>>,
    #[serde(default, deserialize_with = "crate::commands::deserialize_patch")]
    context: Option<Option<String>>,
}

fn edit(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let input: EditReadingInput = ctx.parse_input()?;
    let mut sets: Vec<(&str, Sql)> = Vec::new();
    if let Some(at) = input.at.as_deref() {
        let held = instant(ctx.connection(), at)?.map_err(|detail| VaultError::InvalidInput {
            name: "at".to_owned(),
            detail,
        })?;
        let held_ms =
            crate::clock::parse_iso_ms(&held).ok_or_else(|| VaultError::InvalidInput {
                name: "at".to_owned(),
                detail: "not an ISO-8601 UTC instant".to_owned(),
            })?;
        sets.push(("at", Sql::Integer(held_ms)));
    }
    if let Some(offset_min) = input.offset_min {
        sets.push(("offset_min", offset_min.map_or(Sql::Null, Sql::Integer)));
    }
    if let Some(sleep_on) = &input.sleep_on {
        sets.push((
            "sleep_on",
            match sleep_on.as_deref().map(str::trim) {
                Some(day) if !day.is_empty() => Sql::Text(day.to_owned()),
                _ => Sql::Null,
            },
        ));
    }
    if let Some(value) = input.value {
        sets.push(("value", Sql::Real(value)));
    }
    if let Some(second) = input.value2 {
        sets.push(("value2", second.map_or(Sql::Null, Sql::Real)));
    }
    if let Some(context) = &input.context {
        sets.push((
            "context",
            match context.as_deref().map(str::trim) {
                Some(text) if !text.is_empty() => Sql::Text(text.to_owned()),
                _ => Sql::Null,
            },
        ));
    }
    if !sets.is_empty() {
        let assignments = sets
            .iter()
            .enumerate()
            .map(|(at, (column, _))| format!("{column} = ?{}", at + 2))
            .collect::<Vec<_>>()
            .join(", ");
        let mut values = vec![Sql::Blob(crate::id::parse_id_bytes(&input.id)?.to_vec())];
        values.extend(sets.into_iter().map(|(_, value)| value));
        ctx.connection().execute(
            &format!("UPDATE reading SET {assignments} WHERE id = ?1"),
            rusqlite::params_from_iter(values),
        )?;
    }
    ctx.touch(&input.id)?;
    crate::commands::mention::stage_item_pins(ctx, &input.id, Kind::Reading)?;
    with_rev(
        ctx,
        &input.id,
        serde_json::json!({ "id": input.id, "reading_id": input.id }),
    )
}

// ---------------------------------------------------------------------------------------------
// reads
// ---------------------------------------------------------------------------------------------

/// One reading, as a list or a chart reads it.
#[derive(Debug, Clone, PartialEq)]
pub struct ReadingRow {
    pub id: String,
    pub person_id: String,
    pub metric: String,
    pub at: String,
    pub offset_min: Option<i64>,
    pub sleep_on: Option<String>,
    pub value: f64,
    pub value2: Option<f64>,
    pub context: Option<String>,
    /// The figure spelled in the member's units (`72.4 kg`, `159.6 lb`, `120/80 mmHg`): a reading
    /// has no title, so this is what a row says.
    pub shown: String,
}

const COLUMNS: &str = "r.id, r.person_id, r.metric, r.at, r.offset_min, r.sleep_on, r.value, r.value2, r.context, h.unit";

fn row_of(row: &rusqlite::Row<'_>, units: Units) -> rusqlite::Result<ReadingRow> {
    let (value, value2, unit): (f64, Option<f64>, String) = (row.get(6)?, row.get(7)?, row.get(9)?);
    Ok(ReadingRow {
        id: crate::id::get_id(row, 0)?,
        person_id: crate::id::get_id(row, 1)?,
        metric: row.get(2)?,
        at: crate::clock::format_iso_ms(row.get::<_, i64>(3)?),
        offset_min: row.get(4)?,
        sleep_on: row.get(5)?,
        value,
        value2,
        context: row.get(8)?,
        shown: units.show(&unit, value, value2),
    })
}

/// A person's readings of one metric between two instants (`[from, to)`), oldest first: a walk of
/// `reading_by_person` that stops at the limit, the trash left out.
pub const OVER_TIME_SQL: &str =
    "SELECT r.id, r.person_id, r.metric, r.at, r.offset_min, r.sleep_on, r.value, r.value2, r.context, h.unit
       FROM reading r
       JOIN entity e ON e.id = r.id
       JOIN health_metric h ON h.code = r.metric
      WHERE r.person_id = ?1 AND r.metric = ?2 AND r.at >= ?3 AND r.at < ?4
        AND e.deleted_at IS NULL
      ORDER BY r.at, r.id
      LIMIT 500";

/// The latest live reading of one metric for a person: the end of `reading_by_person`.
pub const LATEST_SQL: &str =
    "SELECT r.id, r.person_id, r.metric, r.at, r.offset_min, r.sleep_on, r.value, r.value2, r.context, h.unit
       FROM reading r
       JOIN entity e ON e.id = r.id
       JOIN health_metric h ON h.code = r.metric
      WHERE r.person_id = ?1 AND r.metric = ?2 AND e.deleted_at IS NULL
      ORDER BY r.at DESC, r.id DESC
      LIMIT 1";

/// The metrics a reading may be of, from the file.
pub const READING_METRICS_SQL: &str =
    "SELECT code FROM health_metric WHERE cadence = 'reading' ORDER BY code";

/// A person's readings of a metric over time, oldest first.
///
/// # Errors
///
/// A read the file refuses.
pub fn over_time(
    connection: &rusqlite::Connection,
    person: &str,
    metric: &str,
    from: &str,
    to: &str,
    units: Units,
) -> Result<Vec<ReadingRow>> {
    debug_assert!(OVER_TIME_SQL.contains(COLUMNS));
    let (Some(from_ms), Some(to_ms)) = (
        crate::clock::parse_iso_ms(from),
        crate::clock::parse_iso_ms(to),
    ) else {
        return Ok(Vec::new());
    };
    let mut statement = connection.prepare_cached(OVER_TIME_SQL)?;
    let rows = statement
        .query_map(
            rusqlite::params![crate::id::parse_id_bytes(person)?, metric, from_ms, to_ms],
            |row| row_of(row, units),
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Health's summary: the latest live reading of each metric a person has, by metric. One bounded
/// probe of the index per reading metric.
///
/// # Errors
///
/// A read the file refuses.
pub fn latest(
    connection: &rusqlite::Connection,
    person: &str,
    units: Units,
) -> Result<BTreeMap<String, ReadingRow>> {
    let person_bytes = crate::id::parse_id_bytes(person)?;
    let metrics = connection
        .prepare_cached(READING_METRICS_SQL)?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut probe = connection.prepare_cached(LATEST_SQL)?;
    let mut out = BTreeMap::new();
    for metric in metrics {
        if let Some(found) = probe
            .query_row(rusqlite::params![person_bytes, metric], |row| {
                row_of(row, units)
            })
            .optional()?
        {
            out.insert(metric, found);
        }
    }
    Ok(out)
}

#[must_use]
pub fn definitions() -> Vec<CommandDefinition> {
    const ADD: &[CommandCondition] = &[CommandCondition {
        predicate: "a_reading_is_of_a_reading_metric_with_the_figures_it_has",
        check: pre_add,
    }];
    const EDIT: &[CommandCondition] = &[
        STALE_GUARD[0],
        STALE_GUARD[1],
        CommandCondition {
            predicate: "a_live_reading_keeps_the_figures_its_metric_has",
            check: pre_edit,
        },
    ];
    vec![
        CommandDefinition::plain(
            "reading.add",
            "reading",
            concat!(
                r#"{
              "type": "object",
              "required": ["metric", "at", "value"],
              "additionalProperties": false,
              "properties": {
                "id": { "type": "string", "minLength": 1 },
                "person_id": { "type": "string", "minLength": 1 },
                "metric": { "type": "string", "minLength": 1 },
                "at": { "type": "string", "minLength": 1 },
                "offset_min": { "type": ["integer", "null"], "minimum": -1080, "maximum": 1080 },
                "sleep_on": { "type": ["string", "null"], "pattern": "^[0-9]{4}-[0-9]{2}-[0-9]{2}$" },
                "value": { "type": "number" },
                "value2": { "type": ["number", "null"] },
                "context": { "type": "string", "minLength": 1 },
                "#,
                crate::commands::mention::pins_property!(),
                r#"
              }
            }"#
            ),
            Idempotency::Once,
            ADD,
            add,
        ),
        CommandDefinition::plain(
            "reading.edit",
            "reading",
            concat!(
                r#"{
              "type": "object",
              "required": ["id"],
              "additionalProperties": false,
              "properties": {
                "id": { "type": "string", "minLength": 1 },
                "at": { "type": "string", "minLength": 1 },
                "offset_min": { "type": ["integer", "null"], "minimum": -1080, "maximum": 1080 },
                "sleep_on": { "type": ["string", "null"], "pattern": "^[0-9]{4}-[0-9]{2}-[0-9]{2}$" },
                "value": { "type": "number" },
                "value2": { "type": ["number", "null"] },
                "context": { "type": ["string", "null"] },
                "expected_rev": { "type": "integer", "minimum": 0 },
                "#,
                crate::commands::mention::pins_property!(),
                r#"
              }
            }"#
            ),
            Idempotency::Idempotent,
            EDIT,
            edit,
        ),
    ]
}
