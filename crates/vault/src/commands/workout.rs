//! `workout.*`: a workout is its own kind (L1): an entity of kind `workout` whose kind row holds its
//! span, its place, its figures and its own `notes`, and whose kind of workout (`type_id`) is a
//! `workout_kind` concept. The people it was done with are `with` edges.
//!
//! A member logs one by hand (`workout.add`) and changes it (`workout.edit`); the trash, a star,
//! a tag and a rename of the shared kind are the shared verbs. A workout the health store follows
//! is the same row with a `source`: **`workout.edit` does not refuse it** (L6, A12). The follower's
//! three-way merge ([`crate::commands::follow`]) keeps the figure the member set and shows the
//! store's as "Phone says X", field by field, so the member's edit and the store's next read no
//! longer contradict each other.
//!
//! What a record of the `health` store says of a workout becomes a row through [`MAP`] (the
//! engine reads the columns named in `fields`; there is no child: a figure is a column).
//!
//! **One read, "what happened on this day"** ([`on_day`]): the workouts that started in a span of
//! instants, an index walk of `activity_by_start`. People's `touch` is the other half of the same
//! read; Calendar's day view calls both.

use rusqlite::OptionalExtension;
use rusqlite::types::Value as Sql;
use serde_json::{Map, Value as Json};

use crate::commands::edge::{self, Extras};
use crate::commands::entity::{self, STALE_GUARD, lookup_live, require, with_rev};
use crate::commands::follow::{Gone, Match, OriginRow, SystemMap, canonical_instants};
use crate::commands::tag::{ensure_concept, find_concept};
use crate::commands::{CommandCondition, CommandCtx, CommandDefinition, Idempotency};
use crate::error::{Result, VaultError};
use crate::model::{Kind, Rel, fold_label};

/// The most a workout's own words may weigh: a size budget, the command's on purpose (a column's
/// CHECK would have to be migrated to tune it).
pub const NOTES_BUDGET_BYTES: usize = 16 * 1024;

/// The most people one workout may be logged `with`.
pub const MAX_WITH: usize = 50;

/// The columns of `activity` a health store states, besides its kind and span: the figures.
pub const MEASURES: [&str; 6] = [
    "recorded_by",
    "moving_s",
    "distance_m",
    "energy_kcal",
    "heart_bpm",
    "climb_m",
];

// ---------------------------------------------------------------------------------------------
// following the health store: the map
// ---------------------------------------------------------------------------------------------

/// What the health store states of a workout: its kind (the store's word, placed by [`shape`]),
/// its span and its figures. A workout the store no longer holds stays, as the vault is the copy
/// that outlives the phone's store; a new phone finds it again by kind and minute.
pub const MAP: SystemMap = SystemMap {
    system: "health",
    command: "follow.health",
    kind: Kind::Workout,
    claims: None,
    fields: &[
        "type_id",
        "starts",
        "ends",
        "offset_min",
        "recorded_by",
        "moving_s",
        "distance_m",
        "energy_kcal",
        "heart_bpm",
        "climb_m",
    ],
    fixed: &[],
    children: &[],
    match_on: &[Match::Column("type_id"), Match::Second("starts")],
    gone: Gone::Forget,
    window: Some("starts"),
    defaults: no_defaults,
    founds: None,
    shape,
    settle: nothing_to_settle,
    added: None,
};

fn no_defaults(
    _: &rusqlite::Connection,
    _: &OriginRow,
) -> Result<Vec<(&'static str, rusqlite::types::Value)>> {
    Ok(Vec::new())
}

fn nothing_to_settle(_: &CommandCtx<'_, '_>, _: &str) -> Result<()> {
    Ok(())
}

/// Read a store's record into the form the vault holds: the store's word for the kind becomes the
/// workout kind it names (minted when this vault has not met the word), the instants become the
/// one spelling the vault writes, and an untitled workout is titled by its kind.
fn shape(
    ctx: &CommandCtx<'_, '_>,
    fields: &mut Map<String, Json>,
) -> std::result::Result<(), String> {
    let word = fields
        .remove("kind")
        .and_then(|kind| kind.as_str().map(str::to_owned))
        .ok_or("a workout states its kind")?;
    let kind = ensure_concept(ctx, Kind::WorkoutKind, &word).map_err(|error| error.to_string())?;
    let kind_bytes = crate::id::parse_id_bytes(&kind).map_err(|error| error.to_string())?;
    let connection = ctx.connection();
    let named: String = connection
        .query_row(
            "SELECT title FROM entity WHERE id = ?1",
            [kind_bytes],
            |row| row.get(0),
        )
        .map_err(|error| error.to_string())?;
    fields.entry("title").or_insert_with(|| Json::String(named));
    fields.insert("type_id".to_owned(), Json::String(kind));
    if !fields.contains_key("starts") {
        return Err("Choose when the workout started.".to_owned());
    }
    canonical_instants(fields, &["starts", "ends"]);
    for name in ["starts", "ends"] {
        let Some(text) = fields.get(name).and_then(Json::as_str) else {
            continue;
        };
        // The one form the column holds: anything else is a record the vault cannot keep.
        let held: Option<String> = connection
            .query_row("SELECT strftime('%Y-%m-%dT%H:%M:%fZ', ?1)", [text], |row| {
                row.get(0)
            })
            .map_err(|error| error.to_string())?;
        if held.as_deref() != Some(text) {
            return Err(format!("`{text}` is not an instant"));
        }
    }
    if let (Some(starts), Some(ends)) = (
        fields.get("starts").and_then(Json::as_str),
        fields.get("ends").and_then(Json::as_str),
    ) && ends < starts
    {
        return Err("A workout can’t end before it starts.".to_owned());
    }
    if fields.get("offset_min").is_some_and(Json::is_null) {
        fields.remove("offset_min");
    }
    if let Some(offset) = fields.get("offset_min") {
        let Some(minutes) = offset.as_i64() else {
            return Err("`offset_min` must be an integer minute offset".to_owned());
        };
        if !(-1080..=1080).contains(&minutes) {
            return Err("`offset_min` must be between -1080 and 1080".to_owned());
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// a workout a member logs by hand
// ---------------------------------------------------------------------------------------------

/// An instant as the vault writes it, or the sentence that says it is not one.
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

/// A whole-number measure read from any JSON number, rounded (`142.0` is a valid integer).
fn whole<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<i64>, D::Error> {
    let number: Option<f64> = serde::Deserialize::deserialize(deserializer)?;
    Ok(number.filter(|n| n.is_finite()).map(|n| n.round() as i64))
}

/// [`whole`] with patch semantics: absent is `None`, `null` is `Some(None)`.
fn whole_patch<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<Option<i64>>, D::Error> {
    whole(deserializer).map(Some)
}

/// A sentence when the place is not a live place.
fn place_refusal(connection: &rusqlite::Connection, place: &str) -> Result<Option<String>> {
    Ok(match lookup_live(connection, place)? {
        Err(sentence) => Some(sentence),
        Ok(found) if found.kind != Kind::Place => Some(format!(
            "“{}” is a {}, not a place",
            found.title,
            found.kind.noun()
        )),
        Ok(_) => None,
    })
}

/// A sentence when the people a workout is `with` are not live people.
fn with_refusal(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let Some(people) = ctx.input.get("people").and_then(Json::as_array) else {
        return Ok(None);
    };
    if people.len() > MAX_WITH {
        return Ok(Some(format!(
            "Choose at most {MAX_WITH} people for a workout."
        )));
    }
    for person in people.iter().filter_map(Json::as_str) {
        match lookup_live(ctx.connection(), person)? {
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
    }
    Ok(None)
}

fn notes_refusal(ctx: &CommandCtx<'_, '_>) -> Option<String> {
    let notes = ctx.optional_str("notes")?;
    (notes.len() > NOTES_BUDGET_BYTES)
        .then(|| "Those notes are too long. Shorten them and try again.".to_owned())
}

fn pre_add(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let connection = ctx.connection();
    let starts = match instant(connection, ctx.required_str("starts")?)? {
        Ok(starts) => starts,
        Err(sentence) => return Ok(Some(sentence)),
    };
    if let Some(ends) = ctx.optional_str("ends") {
        match instant(connection, ends)? {
            Ok(ends) if ends < starts => {
                return Ok(Some("A workout can’t end before it starts.".to_owned()));
            }
            Ok(_) => {}
            Err(sentence) => return Ok(Some(sentence)),
        }
    }
    if let Some(place) = ctx.optional_str("place_id")
        && let Some(sentence) = place_refusal(connection, place)?
    {
        return Ok(Some(sentence));
    }
    if let Some(sentence) = notes_refusal(ctx) {
        return Ok(Some(sentence));
    }
    with_refusal(ctx)
}

#[derive(serde::Deserialize)]
struct AddWorkoutInput {
    id: Option<String>,
    #[serde(rename = "type")]
    workout_type: Option<String>,
    title: Option<String>,
    starts: String,
    ends: Option<String>,
    offset_min: Option<i64>,
    place_id: Option<String>,
    notes: Option<String>,
    #[serde(default)]
    people: Vec<String>,
    exercises: Option<Vec<super::gym::Exercise>>,
    recorded_by: Option<String>,
    #[serde(default, deserialize_with = "whole")]
    moving_s: Option<i64>,
    distance_m: Option<f64>,
    energy_kcal: Option<f64>,
    #[serde(default, deserialize_with = "whole")]
    heart_bpm: Option<i64>,
    climb_m: Option<f64>,
}

/// Make the people a workout is `with` exactly `people`: the others are joined, the rest let go.
fn set_with(ctx: &CommandCtx<'_, '_>, id: &str, people: &[String]) -> Result<()> {
    let connection = ctx.connection();
    let id_bytes = crate::id::parse_id_bytes(id)?;
    let held = connection
        .prepare_cached("SELECT to_id FROM edge WHERE from_id = ?1 AND rel = 'with'")?
        .query_map([id_bytes], |row| crate::id::get_id(row, 0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for gone in held.iter().filter(|held| !people.contains(held)) {
        connection.execute(
            "DELETE FROM edge WHERE from_id = ?1 AND rel = 'with' AND to_id = ?2",
            [id_bytes, crate::id::parse_id_bytes(gone)?],
        )?;
    }
    for person in people.iter().filter(|person| !held.contains(person)) {
        edge::put(ctx, id, Rel::With, person, None, &Extras::default())?;
    }
    Ok(())
}

fn add(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let input: AddWorkoutInput = ctx.parse_input()?;
    let connection = ctx.connection();
    let word = if input.exercises.is_some() {
        "Strength"
    } else {
        input.workout_type.as_deref().unwrap_or("workout")
    };
    let kind = ensure_concept(ctx, Kind::WorkoutKind, word)?;
    let kind_bytes = crate::id::parse_id_bytes(&kind)?;
    let named: String = connection.query_row(
        "SELECT title FROM entity WHERE id = ?1",
        [kind_bytes],
        |row| row.get(0),
    )?;
    let title = input
        .title
        .as_deref()
        .map(str::trim)
        .filter(|title| !title.is_empty())
        .unwrap_or(&named);
    // the id the phone minted first when it named one (a card shows it before the tap)
    let id = match input.id.as_deref() {
        Some(id) => {
            ctx.insert_entity_as(id, Kind::Workout, title)?;
            id.to_owned()
        }
        None => ctx.insert_entity(Kind::Workout, title)?,
    };
    crate::commands::mention::stage_pins(ctx, &id, "")?;
    let invalid = |name: &str, detail: String| VaultError::InvalidInput {
        name: name.to_owned(),
        detail,
    };
    let starts = instant(connection, &input.starts)?.map_err(|detail| invalid("starts", detail))?;
    let starts_ms = crate::clock::parse_iso_ms(&starts)
        .ok_or_else(|| invalid("starts", "not an ISO-8601 UTC instant".to_owned()))?;
    let ends_ms = match input.ends.as_deref() {
        Some(ends) => {
            let text = instant(connection, ends)?.map_err(|detail| invalid("ends", detail))?;
            Some(
                crate::clock::parse_iso_ms(&text)
                    .ok_or_else(|| invalid("ends", "not an ISO-8601 UTC instant".to_owned()))?,
            )
        }
        None => None,
    };
    connection.execute(
        "INSERT INTO activity (is_exercise, kind, id, type_id, starts, ends, offset_min, place_id, recorded_by, moving_s,
                              distance_m, energy_kcal, heart_bpm, climb_m, notes)
         VALUES (1, 'workout', ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
        rusqlite::params![
            crate::id::parse_id_bytes(&id)?,
            kind_bytes,
            starts_ms,
            ends_ms,
            input.offset_min,
            crate::id::parse_opt_id_bytes(input.place_id.as_deref())?,
            input.recorded_by,
            input.moving_s,
            input.distance_m,
            input.energy_kcal,
            input.heart_bpm,
            input.climb_m,
            input
                .notes
                .as_deref()
                .filter(|notes| !notes.trim().is_empty()),
        ],
    )?;
    set_with(ctx, &id, &input.people)?;
    if let Some(exercises) = &input.exercises {
        super::gym::save(ctx, &id, exercises)?;
        return super::health_log::saved(ctx, &id);
    }
    Ok(serde_json::json!({ "id": id, "workout_id": id }))
}

fn pre_edit(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let connection = ctx.connection();
    let id = ctx.required_str("id")?;
    match lookup_live(connection, id)? {
        Err(sentence) => return Ok(Some(sentence)),
        Ok(found) if found.kind != Kind::Workout => {
            return Ok(Some(format!(
                "“{}” is a {}, not a workout",
                found.title,
                found.kind.noun()
            )));
        }
        Ok(_) => {}
    }
    if ctx
        .input
        .get("title")
        .and_then(Json::as_str)
        .is_some_and(|title| title.trim().is_empty())
    {
        return Ok(Some("Enter a title for the workout.".to_owned()));
    }
    // NOTHING HERE REFUSES A FOLLOWED WORKOUT (L6): the merge keeps the member's figure.
    let (starts, ends): (String, Option<String>) = connection.query_row(
        "SELECT starts, ends FROM activity WHERE id = ?1",
        [crate::id::parse_id_bytes(id)?],
        |row| {
            Ok((
                crate::clock::format_iso_ms(row.get::<_, i64>(0)?),
                row.get::<_, Option<i64>>(1)?
                    .map(crate::clock::format_iso_ms),
            ))
        },
    )?;
    let starts = match ctx.optional_str("starts") {
        Some(text) => match instant(connection, text)? {
            Ok(starts) => starts,
            Err(sentence) => return Ok(Some(sentence)),
        },
        None => starts,
    };
    let ends = match ctx.input.get("ends") {
        Some(Json::String(text)) => match instant(connection, text)? {
            Ok(ends) => Some(ends),
            Err(sentence) => return Ok(Some(sentence)),
        },
        Some(_) => None,
        None => ends,
    };
    if ends.is_some_and(|ends| ends < starts) {
        return Ok(Some("A workout can’t end before it starts.".to_owned()));
    }
    if let Some(place) = ctx.optional_str("place_id")
        && let Some(sentence) = place_refusal(connection, place)?
    {
        return Ok(Some(sentence));
    }
    if let Some(sentence) = notes_refusal(ctx) {
        return Ok(Some(sentence));
    }
    with_refusal(ctx)
}

#[derive(serde::Deserialize)]
struct EditWorkoutInput {
    id: String,
    #[serde(rename = "type")]
    workout_type: Option<String>,
    title: Option<String>,
    starts: Option<String>,
    #[serde(default, deserialize_with = "crate::commands::deserialize_patch")]
    ends: Option<Option<String>>,
    #[serde(default, deserialize_with = "crate::commands::deserialize_patch")]
    offset_min: Option<Option<i64>>,
    #[serde(default, deserialize_with = "crate::commands::deserialize_patch")]
    place_id: Option<Option<String>>,
    #[serde(default, deserialize_with = "crate::commands::deserialize_patch")]
    notes: Option<Option<String>>,
    people: Option<Vec<String>>,
    exercises: Option<Vec<super::gym::Exercise>>,
    #[serde(default, deserialize_with = "crate::commands::deserialize_patch")]
    recorded_by: Option<Option<String>>,
    #[serde(default, deserialize_with = "whole_patch")]
    moving_s: Option<Option<i64>>,
    #[serde(default, deserialize_with = "crate::commands::deserialize_patch")]
    distance_m: Option<Option<f64>>,
    #[serde(default, deserialize_with = "crate::commands::deserialize_patch")]
    energy_kcal: Option<Option<f64>>,
    #[serde(default, deserialize_with = "whole_patch")]
    heart_bpm: Option<Option<i64>>,
    #[serde(default, deserialize_with = "crate::commands::deserialize_patch")]
    climb_m: Option<Option<f64>>,
}

fn edit(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let input: EditWorkoutInput = ctx.parse_input()?;
    crate::commands::mention::stage_pins(ctx, &input.id, "")?;
    let connection = ctx.connection();
    if let Some(title) = input.title.as_deref().map(str::trim) {
        entity::rename(ctx, &input.id, title)?;
    }
    let mut sets: Vec<(&str, Sql)> = Vec::new();
    if let Some(word) = input.workout_type.as_deref() {
        let kind = ensure_concept(ctx, Kind::WorkoutKind, word)?;
        sets.push((
            "type_id",
            Sql::Blob(crate::id::parse_id_bytes(&kind)?.to_vec()),
        ));
    }
    for (column, value) in [("starts", input.starts.as_deref())] {
        if let Some(text) = value {
            let held = instant(connection, text)?.map_err(|detail| VaultError::InvalidInput {
                name: column.to_owned(),
                detail,
            })?;
            let held_ms =
                crate::clock::parse_iso_ms(&held).ok_or_else(|| VaultError::InvalidInput {
                    name: column.to_owned(),
                    detail: "not an ISO-8601 UTC instant".to_owned(),
                })?;
            sets.push((column, Sql::Integer(held_ms)));
        }
    }
    if let Some(ends) = &input.ends {
        let held = match ends {
            Some(text) => {
                let canonical =
                    instant(connection, text)?.map_err(|detail| VaultError::InvalidInput {
                        name: "ends".to_owned(),
                        detail,
                    })?;
                let ms = crate::clock::parse_iso_ms(&canonical).ok_or_else(|| {
                    VaultError::InvalidInput {
                        name: "ends".to_owned(),
                        detail: "not an ISO-8601 UTC instant".to_owned(),
                    }
                })?;
                Sql::Integer(ms)
            }
            None => Sql::Null,
        };
        sets.push(("ends", held));
    }
    if let Some(offset_min) = input.offset_min {
        sets.push(("offset_min", offset_min.map_or(Sql::Null, Sql::Integer)));
    }
    if let Some(place_id) = &input.place_id {
        let val = match place_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(pid) => Sql::Blob(crate::id::parse_id_bytes(pid)?.to_vec()),
            None => Sql::Null,
        };
        sets.push(("place_id", val));
    }
    let text = |value: &Option<Option<String>>| {
        value
            .as_ref()
            .map(|value| match value.as_deref().map(str::trim) {
                Some(text) if !text.is_empty() => Sql::Text(text.to_owned()),
                _ => Sql::Null,
            })
    };
    if let Some(value) = text(&input.notes) {
        sets.push(("notes", value));
    }
    if let Some(value) = text(&input.recorded_by) {
        sets.push(("recorded_by", value));
    }
    for (column, value) in [
        (
            "moving_s",
            input.moving_s.map(|v| v.map_or(Sql::Null, Sql::Integer)),
        ),
        (
            "heart_bpm",
            input.heart_bpm.map(|v| v.map_or(Sql::Null, Sql::Integer)),
        ),
        (
            "distance_m",
            input.distance_m.map(|v| v.map_or(Sql::Null, Sql::Real)),
        ),
        (
            "energy_kcal",
            input.energy_kcal.map(|v| v.map_or(Sql::Null, Sql::Real)),
        ),
        (
            "climb_m",
            input.climb_m.map(|v| v.map_or(Sql::Null, Sql::Real)),
        ),
    ] {
        if let Some(value) = value {
            sets.push((column, value));
        }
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
        // One statement: the table's checks judge the row after it (a span moved whole).
        connection.execute(
            &format!("UPDATE activity SET {assignments} WHERE id = ?1"),
            rusqlite::params_from_iter(values),
        )?;
    }
    if let Some(people) = &input.people {
        set_with(ctx, &input.id, people)?;
    }
    if let Some(exercises) = &input.exercises {
        super::gym::save(ctx, &input.id, exercises)?;
    }
    ctx.touch(&input.id)?;
    require(connection, &input.id)?;
    with_rev(
        ctx,
        &input.id,
        serde_json::json!({ "id": input.id, "workout_id": input.id }),
    )
}

// ---------------------------------------------------------------------------------------------
// what happened on a day
// ---------------------------------------------------------------------------------------------

/// The most workouts a day's read holds: a day has a handful, and a store that states a thousand
/// in one is read in pages by [`on_day`]'s caller moving `from`.
pub const DAY_LIMIT: i64 = 200;

/// The workouts that started in `[from, to)`, in the order they started: a walk of
/// `activity_by_start` that stops at [`DAY_LIMIT`]. Calendar's day view calls it with the day's two
/// instants (it owns the member's zone), and joins People's touches to the same day.
pub const ON_DAY_SQL: &str =
    "SELECT w.id, e.title, k.title, w.starts, w.ends, w.offset_min, w.place_id,
            w.moving_s, w.distance_m, w.energy_kcal, w.heart_bpm, w.climb_m, w.recorded_by,
            w.notes
       FROM activity w
       CROSS JOIN entity e ON e.id = w.id
       CROSS JOIN entity k ON k.id = w.type_id
      WHERE w.kind = 'workout' AND w.starts >= ?1 AND w.starts < ?2 AND e.deleted_at IS NULL
      ORDER BY w.starts, w.id
      LIMIT 200";

/// One workout of a day, as the day's list shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct DayWorkout {
    pub id: String,
    pub title: String,
    /// The kind of workout, as its concept is titled ("Run").
    pub kind: String,
    pub starts: String,
    pub ends: Option<String>,
    pub offset_min: Option<i64>,
    pub place_id: Option<String>,
    pub moving_s: Option<i64>,
    /// The distance as the member reads it, in their units.
    pub distance: Option<String>,
    pub energy_kcal: Option<f64>,
    pub heart_bpm: Option<i64>,
    pub climb_m: Option<f64>,
    pub recorded_by: Option<String>,
    pub notes: Option<String>,
}

/// What happened between two instants, of the workouts half: see [`ON_DAY_SQL`].
///
/// # Errors
///
/// A read the file refuses.
pub fn on_day(
    connection: &rusqlite::Connection,
    from: &str,
    to: &str,
    units: crate::commands::measurement::Units,
) -> Result<Vec<DayWorkout>> {
    let (Some(from_ms), Some(to_ms)) = (
        crate::clock::parse_iso_ms(from),
        crate::clock::parse_iso_ms(to),
    ) else {
        return Ok(Vec::new());
    };
    let mut statement = connection.prepare_cached(ON_DAY_SQL)?;
    let rows = statement
        .query_map([from_ms, to_ms], |row| {
            Ok(DayWorkout {
                id: crate::id::get_id(row, 0)?,
                title: row.get(1)?,
                kind: row.get(2)?,
                starts: crate::clock::format_iso_ms(row.get::<_, i64>(3)?),
                ends: row
                    .get::<_, Option<i64>>(4)?
                    .map(crate::clock::format_iso_ms),
                offset_min: row.get(5)?,
                place_id: crate::id::get_opt_id(row, 6)?,
                moving_s: row.get(7)?,
                distance: row
                    .get::<_, Option<f64>>(8)?
                    .map(|metres| units.distance(metres)),
                energy_kcal: row.get(9)?,
                heart_bpm: row.get(10)?,
                climb_m: row.get(11)?,
                recorded_by: row.get(12)?,
                notes: row.get(13)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// The touches that started in `[from, to)`, the other half of "what happened on this day": a
/// walk of `activity_by_start`.
pub const TOUCHES_ON_DAY_SQL: &str = "SELECT t.id, k.title, t.starts, t.ends, t.notes
       FROM activity t
       CROSS JOIN entity e ON e.id = t.id
       CROSS JOIN entity k ON k.id = t.type_id
      WHERE t.kind = 'touch' AND t.starts >= ?1 AND t.starts < ?2 AND e.deleted_at IS NULL
      ORDER BY t.starts, t.id
      LIMIT 200";

/// One touch of a day: its id, its kind's title, its span and its words.
#[derive(Debug, Clone, PartialEq)]
pub struct DayTouch {
    pub id: String,
    pub kind: String,
    pub starts: String,
    pub ends: Option<String>,
    pub notes: Option<String>,
}

/// What happened between two instants: the workouts and the touches, each in the order they began.
#[derive(Debug, Clone, PartialEq)]
pub struct WhatHappened {
    pub workouts: Vec<DayWorkout>,
    pub touches: Vec<DayTouch>,
}

/// The one read "what happened on this day" over both kinds: Calendar's day view calls it with the
/// day's two instants.
///
/// # Errors
///
/// A read the file refuses.
pub fn what_happened(
    connection: &rusqlite::Connection,
    from: &str,
    to: &str,
    units: crate::commands::measurement::Units,
) -> Result<WhatHappened> {
    let workouts = on_day(connection, from, to, units)?;
    let (Some(from_ms), Some(to_ms)) = (
        crate::clock::parse_iso_ms(from),
        crate::clock::parse_iso_ms(to),
    ) else {
        return Ok(WhatHappened {
            workouts,
            touches: Vec::new(),
        });
    };
    let touches = connection
        .prepare_cached(TOUCHES_ON_DAY_SQL)?
        .query_map([from_ms, to_ms], |row| {
            Ok(DayTouch {
                id: crate::id::get_id(row, 0)?,
                kind: row.get(1)?,
                starts: crate::clock::format_iso_ms(row.get::<_, i64>(2)?),
                ends: row
                    .get::<_, Option<i64>>(3)?
                    .map(crate::clock::format_iso_ms),
                notes: row.get(4)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(WhatHappened { workouts, touches })
}

/// The people a workout was done with, by the order they were joined.
///
/// # Errors
///
/// A read the file refuses.
pub fn people_with(connection: &rusqlite::Connection, id: &str) -> Result<Vec<String>> {
    Ok(connection
        .prepare_cached(
            "SELECT e.to_id FROM edge e JOIN entity p ON p.id = e.to_id
              WHERE e.from_id = ?1 AND e.rel = 'with' AND p.deleted_at IS NULL
              ORDER BY e.created_at, e.to_id",
        )?
        .query_map([crate::id::parse_id_bytes(id)?], |row| {
            crate::id::get_id(row, 0)
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?)
}

/// Whether a workout of `id` is followed by a live store, and which: what "Phone says X" reads
/// beside.
///
/// # Errors
///
/// A read the file refuses.
pub fn followed_by(connection: &rusqlite::Connection, id: &str) -> Result<Option<String>> {
    Ok(connection
        .query_row(
            "SELECT o.label FROM source s JOIN origin o ON o.id = s.origin_id
              WHERE s.entity_id = ?1 AND o.retired_at IS NULL
              ORDER BY o.created_at LIMIT 1",
            [crate::id::parse_id_bytes(id)?],
            |row| row.get(0),
        )
        .optional()?)
}

fn pre_new_kind(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let title = ctx.required_str("title")?;
    if fold_label(title).is_empty() {
        return Ok(Some("A workout kind needs a name.".to_owned()));
    }
    Ok(find_concept(ctx.connection(), Kind::WorkoutKind, title)?
        .map(|_| "There’s already a workout kind with that name.".to_owned()))
}

fn add_kind(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let id = ensure_concept(ctx, Kind::WorkoutKind, ctx.required_str("title")?)?;
    Ok(serde_json::json!({ "id": id }))
}

#[must_use]
pub fn definitions() -> Vec<CommandDefinition> {
    const NEW_KIND: &[CommandCondition] = &[CommandCondition {
        predicate: "workout_kind_is_new_and_named",
        check: pre_new_kind,
    }];
    const ADD: &[CommandCondition] = &[
        super::gym::VALID,
        CommandCondition {
            predicate: "a_workout_starts_on_a_day_and_does_not_end_before_in_a_place_with_people",
            check: pre_add,
        },
    ];
    const EDIT: &[CommandCondition] = &[
        STALE_GUARD[0],
        STALE_GUARD[1],
        CommandCondition {
            predicate: "a_live_workout_that_does_not_end_before_it_starts",
            check: pre_edit,
        },
        super::gym::VALID,
    ];
    vec![
        CommandDefinition::plain(
            "workout.add",
            "workout",
            concat!(
                r#"{
              "type": "object",
              "required": ["starts"],
              "if": {"required":["exercises"]},
              "then": {
                "required": ["id"],
                "propertyNames": {"enum":["id","starts","ends","title","offset_min","exercises"]},
                "properties": {
                  "offset_min": {"type":"integer"},
                  "starts": {"type":"string","pattern":"^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}(:[0-9]{2}(\\.[0-9]{1,3})?)?Z$"},
                  "ends": {"type":"string","pattern":"^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}(:[0-9]{2}(\\.[0-9]{1,3})?)?Z$"}
                }
              },
              "additionalProperties": false,
              "properties": {
                "id": { "type": "string", "minLength": 1 },
                "type": { "type": "string", "minLength": 1, "maxLength": 40 },
                "title": { "type": "string", "minLength": 1, "maxLength": 200 },
                "starts": { "type": "string", "minLength": 1 },
                "ends": { "type": "string", "minLength": 1 },
                "offset_min": { "type": ["integer", "null"], "minimum": -1080, "maximum": 1080 },
                "place_id": { "type": "string", "minLength": 1 },
                "notes": { "type": "string" },
                "#,
                crate::commands::mention::pins_property!(),
                ",",
                super::gym::exercises_property!(),
                r#",
                "people": { "type": "array", "items": { "type": "string", "minLength": 1 }, "maxItems": 50 },
                "recorded_by": { "type": "string", "minLength": 1 },
                "moving_s": { "type": "integer", "minimum": 1 },
                "distance_m": { "type": "number", "minimum": 0 },
                "energy_kcal": { "type": "number", "minimum": 0 },
                "heart_bpm": { "type": "integer", "minimum": 1 },
                "climb_m": { "type": "number", "minimum": 0 }
              }
            }"#
            ),
            Idempotency::Once,
            ADD,
            add,
        ),
        CommandDefinition::plain(
            "workout.edit",
            "workout",
            concat!(
                r#"{
              "type": "object",
              "required": ["id"],
              "if": {"required":["exercises"]},
              "then": {
                "required": ["expected_rev"],
                "propertyNames": {"enum":["id","expected_rev","ends","exercises"]},
                "properties": {"ends": {"type":"string","pattern":"^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}(:[0-9]{2}(\\.[0-9]{1,3})?)?Z$"}}
              },
              "additionalProperties": false,
              "properties": {
                "id": { "type": "string", "minLength": 1 },
                "type": { "type": "string", "minLength": 1, "maxLength": 40 },
                "title": { "type": "string", "maxLength": 200 },
                "starts": { "type": "string", "minLength": 1 },
                "ends": { "type": ["string", "null"], "minLength": 1 },
                "offset_min": { "type": ["integer", "null"], "minimum": -1080, "maximum": 1080 },
                "place_id": { "type": ["string", "null"], "minLength": 1 },
                "notes": { "type": ["string", "null"] },
                "#,
                crate::commands::mention::pins_property!(),
                ",",
                super::gym::exercises_property!(),
                r#",
                "people": { "type": "array", "items": { "type": "string", "minLength": 1 }, "maxItems": 50 },
                "recorded_by": { "type": ["string", "null"] },
                "moving_s": { "type": ["integer", "null"], "minimum": 1 },
                "distance_m": { "type": ["number", "null"], "minimum": 0 },
                "energy_kcal": { "type": ["number", "null"], "minimum": 0 },
                "heart_bpm": { "type": ["integer", "null"], "minimum": 1 },
                "climb_m": { "type": ["number", "null"], "minimum": 0 },
                "expected_rev": { "type": "integer", "minimum": 0 }
              }
            }"#
            ),
            Idempotency::Idempotent,
            EDIT,
            edit,
        ),
        CommandDefinition::plain(
            "workout_kind.add",
            "workout_kind",
            r#"{
              "type": "object",
              "required": ["title"],
              "additionalProperties": false,
              "properties": {
                "title": { "type": "string", "minLength": 1, "maxLength": 40 }
              }
            }"#,
            Idempotency::Once,
            NEW_KIND,
            add_kind,
        ),
    ]
}

#[cfg(test)]
mod whole_number_tests {
    use super::{AddWorkoutInput, EditWorkoutInput};
    use serde_json::json;

    #[test]
    fn whole_measures_read_integers_and_integer_valued_floats_alike() {
        for heart in [json!(142), json!(142.0)] {
            let add: AddWorkoutInput = serde_json::from_value(
                json!({ "starts": "2026-03-04", "moving_s": 1800.0, "heart_bpm": heart }),
            )
            .expect("add input");
            assert_eq!((add.moving_s, add.heart_bpm), (Some(1800), Some(142)));
            let edit: EditWorkoutInput = serde_json::from_value(
                json!({ "id": "w", "moving_s": 1800.0, "heart_bpm": heart }),
            )
            .expect("edit input");
            assert_eq!(
                (edit.moving_s, edit.heart_bpm),
                (Some(Some(1800)), Some(Some(142)))
            );
        }
        let edit: EditWorkoutInput =
            serde_json::from_value(json!({ "id": "w", "heart_bpm": null })).expect("edit input");
        assert_eq!((edit.moving_s, edit.heart_bpm), (None, Some(None)));
    }
}
