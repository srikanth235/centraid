//! A touch (L1): a call, a message, a meet-up, logged in People.
//!
//! A touch is its own kind of item: its `type_id` is a `touch_kind` concept (`call`, `message`,
//! `met-up`, or any word the member adds), `starts` and `ends` are instants, `place_id` is where
//! it happened and `notes` its words. It is joined `with` each person in it by an `edge`. It
//! spawns no separate note, and its title is its kind's word. The latest live touch is cached.
//! Reads use the preceding touch when the latest starts in the future. A person's cadence
//! (`person.cadence_days`) says when they are due ([`due`]).
//!
//! A touch is trashed, restored and deleted for good with the shared `entity` verbs, and its
//! earlier versions are the history's.

use std::collections::BTreeSet;

use rusqlite::{Connection, OptionalExtension};
use serde_json::{Value as Json, json};

use crate::commands::edge::{self, Extras};
use crate::commands::entity::{self, lookup_live};
use crate::commands::person::refusal_unless_live_person;
use crate::commands::tag::{ensure_concept, find_concept};
use crate::commands::{CommandCondition, CommandCtx, CommandDefinition, Idempotency};
use crate::error::Result;
use crate::model::{Kind, Rel};

/// An instant in the clock's one form, or `None` when the text is not one.
fn instant(raw: &str) -> Option<String> {
    crate::time::recurrence::parse_instant_ms(raw).map(crate::clock::format_iso_ms)
}

fn people_of(ctx: &CommandCtx<'_, '_>) -> Vec<String> {
    let mut seen = BTreeSet::new();
    ctx.input
        .get("people")
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
        .filter_map(Json::as_str)
        .filter(|id| seen.insert((*id).to_owned()))
        .map(str::to_owned)
        .collect()
}

/// The touch kind a member's word names: a kind they have by that word, or one the seed gave under
/// its own title (`Met up` is the seeded `met-up`), else a new one of theirs.
fn kind_for(ctx: &CommandCtx<'_, '_>, label: &str) -> Result<String> {
    if let Some(id) = find_concept(ctx.connection(), Kind::TouchKind, label)? {
        return Ok(id);
    }
    let by_title: Option<String> = ctx
        .connection()
        .query_row(
            "SELECT c.id FROM grouping c JOIN entity e ON e.id = c.id
              WHERE c.kind = 'touch_kind' AND e.title = ?1 COLLATE NOCASE
              ORDER BY e.created_at, e.id LIMIT 1",
            [label.trim()],
            |row| crate::id::get_id(row, 0),
        )
        .optional()?;
    match by_title {
        Some(id) => Ok(id),
        None => ensure_concept(ctx, Kind::TouchKind, label),
    }
}

/// A sentence when this is not a live place.
fn place_refusal(connection: &Connection, place: &str) -> Result<Option<String>> {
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

/// The refusals the two verbs share: each person is a live person, the instants are instants and
/// do not run backwards, the place is a place.
fn shared_refusal(ctx: &CommandCtx<'_, '_>, starts: Option<&str>) -> Result<Option<String>> {
    for person in people_of(ctx) {
        if let Some(sentence) = refusal_unless_live_person(ctx.connection(), &person)? {
            return Ok(Some(sentence));
        }
    }
    for key in ["starts", "ends"] {
        if let Some(text) = ctx.optional_str(key)
            && instant(text).is_none()
        {
            return Ok(Some("Enter a real time.".to_string()));
        }
    }
    if let (Some(starts), Some(ends)) = (
        starts.and_then(instant),
        ctx.optional_str("ends").and_then(instant),
    ) && ends < starts
    {
        return Ok(Some("The end can’t be before the start.".to_owned()));
    }
    if let Some(place) = ctx.optional_str("place_id") {
        return place_refusal(ctx.connection(), place);
    }
    if let Some(offset) = ctx.input.get("offset_min")
        && !offset.is_null()
        && offset
            .as_i64()
            .is_none_or(|minutes| !(-1080..=1080).contains(&minutes))
    {
        return Ok(Some(
            "Timezone offset must be between -1080 and 1080 minutes.".to_owned(),
        ));
    }
    Ok(None)
}

fn pre_log(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    if crate::model::fold_label(ctx.required_str("kind")?).is_empty() {
        return Ok(Some("Choose what kind of catch-up it was.".to_owned()));
    }
    if people_of(ctx).is_empty() {
        return Ok(Some("Choose who it was with.".to_owned()));
    }
    if let Some(id) = ctx.optional_str("id")
        && entity::find(ctx.connection(), id)?.is_some()
    {
        return Ok(Some(
            "a touch already holds the id this write minted".to_owned(),
        ));
    }
    shared_refusal(ctx, ctx.optional_str("starts"))
}

/// A touch's own start: the instant it says, else now.
fn starts_of(ctx: &CommandCtx<'_, '_>) -> String {
    ctx.optional_str("starts")
        .and_then(instant)
        .unwrap_or_else(|| ctx.now.clone())
}

fn log(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let connection = ctx.connection();
    let kind = kind_for(ctx, ctx.required_str("kind")?)?;
    let kind_bytes = crate::id::parse_id_bytes(&kind)?;
    let title: String = connection.query_row(
        "SELECT title FROM entity WHERE id = ?1",
        [kind_bytes],
        |row| row.get(0),
    )?;
    let id = match ctx.optional_str("id") {
        Some(id) => {
            ctx.insert_entity_as(id, Kind::Touch, &title)?;
            id.to_owned()
        }
        None => ctx.insert_entity(Kind::Touch, &title)?,
    };
    let id_bytes = crate::id::parse_id_bytes(&id)?;
    crate::commands::mention::stage_pins(ctx, &id, "")?;
    let place_bytes = crate::id::parse_opt_id_bytes(ctx.optional_str("place_id"))?;
    let starts_ms = crate::clock::parse_iso_ms(&starts_of(ctx)).unwrap_or(ctx.now_ms);
    let ends_ms = ctx
        .optional_str("ends")
        .and_then(instant)
        .and_then(|s| crate::clock::parse_iso_ms(&s));
    let offset_min = ctx.input.get("offset_min").and_then(Json::as_i64);
    connection.execute(
        "INSERT INTO activity (kind, id, type_id, starts, ends, offset_min, place_id, notes) VALUES ('touch', ?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        rusqlite::params![
            id_bytes,
            kind_bytes,
            starts_ms,
            ends_ms,
            offset_min,
            place_bytes,
            ctx.optional_str("notes")
                .map(str::trim)
                .filter(|notes| !notes.is_empty()),
        ],
    )?;
    for person in people_of(ctx) {
        edge::put(ctx, &id, Rel::With, &person, None, &Extras::default())?;
        refresh_last_touch(connection, &person)?;
    }
    Ok(json!({ "id": id, "touch_id": id }))
}

#[macro_export]
macro_rules! last_touch_at {
    ($person:literal, $now:literal) => {
        concat!(
            "CASE WHEN ",$person,".last_touch_at > ",$now," THEN (SELECT MAX(touch.starts) \
             FROM edge x INDEXED BY edge_reverse CROSS JOIN activity touch ON touch.id=x.from_id \
             JOIN entity te ON te.id=touch.id AND te.deleted_at IS NULL \
             WHERE x.rel='with' AND x.to_id=",$person,".id AND touch.kind='touch' AND touch.starts<=",$now,") \
             ELSE ",$person,".last_touch_at END"
        )
    }
}

/// Recompute `person.last_touch_at` from live touches linked `'with'` this person.
pub(crate) fn refresh_last_touch(connection: &Connection, person_id: &str) -> Result<()> {
    let person_bytes = crate::id::parse_id_bytes(person_id)?;
    connection.execute(
        "UPDATE person
            SET last_touch_at = (
              SELECT MAX(t.starts)
                FROM edge x
                JOIN activity t ON t.kind = 'touch' AND t.id = x.from_id
                JOIN entity te ON te.id = t.id
               WHERE x.rel = 'with' AND x.to_id = ?1 AND te.deleted_at IS NULL
            )
          WHERE id = ?1",
        [person_bytes],
    )?;
    Ok(())
}

/// Return all person IDs linked `'with'` a touch.
pub(crate) fn people_of_touch(connection: &Connection, touch_id: &str) -> Result<Vec<String>> {
    let touch_bytes = crate::id::parse_id_bytes(touch_id)?;
    let people = connection
        .prepare_cached("SELECT to_id FROM edge WHERE from_id = ?1 AND rel = 'with'")?
        .query_map([touch_bytes], |row| crate::id::get_id(row, 0))?
        .collect::<rusqlite::Result<Vec<String>>>()?;
    Ok(people)
}

/// Recompute `person.last_touch_at` for every person linked `'with'` this touch.
pub(crate) fn refresh_last_touch_for_touch(connection: &Connection, touch_id: &str) -> Result<()> {
    for person_id in people_of_touch(connection, touch_id)? {
        refresh_last_touch(connection, &person_id)?;
    }
    Ok(())
}

fn pre_edit(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let found = match lookup_live(ctx.connection(), ctx.required_str("id")?)? {
        Ok(found) => found,
        Err(sentence) => return Ok(Some(sentence)),
    };
    if found.kind != Kind::Touch {
        return Ok(Some(format!(
            "“{}” is a {}, not a touch",
            found.title,
            found.kind.noun()
        )));
    }
    if ctx
        .optional_str("kind")
        .is_some_and(|kind| crate::model::fold_label(kind).is_empty())
    {
        return Ok(Some("Choose what kind of catch-up it was.".to_owned()));
    }
    if ctx.input.get("people").is_some() && people_of(ctx).is_empty() {
        return Ok(Some("Choose who it was with.".to_owned()));
    }
    if ctx.input.get("append").and_then(Json::as_bool) == Some(true) {
        if ctx
            .optional_str("notes")
            .is_none_or(|text| text.trim().is_empty())
        {
            return Ok(Some("Enter the words to add.".to_owned()));
        }
        if ctx.input.get("expected_rev").is_none() {
            return Ok(Some(
                "Open the latest version before adding to this catch-up.".to_owned(),
            ));
        }
    }
    let found_bytes = crate::id::parse_id_bytes(&found.id)?;
    // The end is judged against the start it will have.
    let held_start: String = ctx.connection().query_row(
        "SELECT starts FROM activity WHERE id = ?1",
        [found_bytes],
        |row| Ok(crate::clock::format_iso_ms(row.get::<_, i64>(0)?)),
    )?;
    let starts = ctx.optional_str("starts").unwrap_or(&held_start);
    if let Some(sentence) = shared_refusal(ctx, Some(starts))? {
        return Ok(Some(sentence));
    }
    // An end already held, kept when only the start moves, must still not run backwards.
    if ctx.input.get("ends").is_none()
        && let Some(start) = ctx.optional_str("starts").and_then(instant)
    {
        let held_end: Option<String> = ctx.connection().query_row(
            "SELECT ends FROM activity WHERE id = ?1",
            [found_bytes],
            |row| {
                Ok(row
                    .get::<_, Option<i64>>(0)?
                    .map(crate::clock::format_iso_ms))
            },
        )?;
        if held_end.is_some_and(|end| end < start) {
            return Ok(Some("The end can’t be before the start.".to_owned()));
        }
    }
    Ok(None)
}

#[derive(serde::Deserialize)]
struct EditInput {
    id: String,
    kind: Option<String>,
    starts: Option<String>,
    #[serde(default, deserialize_with = "crate::commands::deserialize_patch")]
    ends: Option<Option<String>>,
    #[serde(default, deserialize_with = "crate::commands::deserialize_patch")]
    offset_min: Option<Option<i64>>,
    #[serde(default, deserialize_with = "crate::commands::deserialize_patch")]
    place_id: Option<Option<String>>,
    #[serde(default, deserialize_with = "crate::commands::deserialize_patch")]
    notes: Option<Option<String>>,
    #[serde(default)]
    append: bool,
    people: Option<Vec<String>>,
}

fn edit(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let input: EditInput = ctx.parse_input()?;
    crate::commands::mention::stage_pins(ctx, &input.id, "")?;
    let (connection, id) = (ctx.connection(), input.id.as_str());
    let id_bytes = crate::id::parse_id_bytes(id)?;
    if let Some(label) = input.kind.as_deref() {
        let kind = kind_for(ctx, label)?;
        let kind_bytes = crate::id::parse_id_bytes(&kind)?;
        let title: String = connection.query_row(
            "SELECT title FROM entity WHERE id = ?1",
            [kind_bytes],
            |row| row.get(0),
        )?;
        connection.execute(
            "UPDATE activity SET type_id = ?2 WHERE id = ?1",
            rusqlite::params![id_bytes, kind_bytes],
        )?;
        connection.execute(
            "UPDATE entity SET title = ?2 WHERE id = ?1",
            rusqlite::params![id_bytes, title.as_str()],
        )?;
    }
    if let Some(starts_ms) = input
        .starts
        .as_deref()
        .and_then(instant)
        .and_then(|s| crate::clock::parse_iso_ms(&s))
    {
        connection.execute(
            "UPDATE activity SET starts = ?2 WHERE id = ?1",
            rusqlite::params![id_bytes, starts_ms],
        )?;
    }
    if let Some(ends) = input.ends {
        let ends_ms = ends
            .as_deref()
            .and_then(instant)
            .and_then(|s| crate::clock::parse_iso_ms(&s));
        connection.execute(
            "UPDATE activity SET ends = ?2 WHERE id = ?1",
            rusqlite::params![id_bytes, ends_ms],
        )?;
    }
    if let Some(offset_min) = input.offset_min {
        connection.execute(
            "UPDATE activity SET offset_min = ?2 WHERE id = ?1",
            rusqlite::params![id_bytes, offset_min],
        )?;
    }
    if let Some(place) = input.place_id {
        let place_bytes = crate::id::parse_opt_id_bytes(place.as_deref())?;
        connection.execute(
            "UPDATE activity SET place_id = ?2 WHERE id = ?1",
            rusqlite::params![id_bytes, place_bytes],
        )?;
    }
    if let Some(notes) = input.notes {
        let notes = notes.as_deref().map(str::trim).filter(|s| !s.is_empty());
        let merged;
        let updated = if input.append
            && let Some(item) = notes
        {
            let current: Option<String> = connection.query_row(
                "SELECT notes FROM activity WHERE id = ?1",
                [id_bytes],
                |row| row.get(0),
            )?;
            let existing = current.as_deref().unwrap_or_default().trim_end();
            merged = if existing.is_empty() {
                item.to_owned()
            } else {
                format!("{existing}\n{item}")
            };
            Some(merged.as_str())
        } else {
            notes
        };
        connection.execute(
            "UPDATE activity SET notes = ?2 WHERE id = ?1",
            rusqlite::params![id_bytes, updated],
        )?;
    }
    let mut refresh_people: BTreeSet<String> = BTreeSet::new();
    if input.starts.is_some() {
        for person_id in people_of_touch(connection, id)? {
            refresh_people.insert(person_id);
        }
    }
    if input.people.is_some() {
        let wanted: BTreeSet<String> = people_of(ctx).into_iter().collect();
        let held: BTreeSet<String> = connection
            .prepare_cached("SELECT to_id FROM edge WHERE from_id = ?1 AND rel = 'with'")?
            .query_map([id_bytes], |row| crate::id::get_id(row, 0))?
            .collect::<rusqlite::Result<_>>()?;
        for gone in held.difference(&wanted) {
            let gone_bytes = crate::id::parse_id_bytes(gone)?;
            connection.execute(
                "DELETE FROM edge WHERE from_id = ?1 AND rel = 'with' AND to_id = ?2",
                rusqlite::params![id_bytes, gone_bytes],
            )?;
            refresh_people.insert(gone.clone());
        }
        for new in wanted.difference(&held) {
            edge::put(ctx, id, Rel::With, new, None, &Extras::default())?;
            refresh_people.insert(new.clone());
        }
    }
    for person_id in refresh_people {
        refresh_last_touch(connection, &person_id)?;
    }
    ctx.touch(id)?;
    entity::with_rev(ctx, id, json!({ "id": id }))
}

// ---------------------------------------------------------------------------
// Reads
// ---------------------------------------------------------------------------

/// A touch as a screen reads it.
#[derive(Debug, Clone, PartialEq)]
pub struct TouchRow {
    pub id: String,
    /// The touch kind's id and its word (`Call`).
    pub kind_id: String,
    pub kind: String,
    pub starts: String,
    pub ends: Option<String>,
    pub offset_min: Option<i64>,
    pub place_id: Option<String>,
    pub notes: Option<String>,
    /// The people in it, in name order.
    pub people: Vec<String>,
}

/// The touches `with` a person that are not in the trash, newest first; at most `limit`.
///
/// # Errors
/// SQLite's refusal.
pub fn touches_of(connection: &Connection, person: &str, limit: usize) -> Result<Vec<TouchRow>> {
    let person_bytes = crate::id::parse_id_bytes(person)?;
    let mut statement = connection.prepare_cached(
        "SELECT t.id, t.type_id, k.title, t.starts, t.ends, t.offset_min, t.place_id, t.notes
           FROM edge w JOIN activity t ON t.kind = 'touch' AND t.id = w.from_id
           JOIN entity te ON te.id = t.id AND te.deleted_at IS NULL
           JOIN entity k ON k.id = t.type_id
          WHERE w.to_id = ?1 AND w.rel = 'with'
          ORDER BY t.starts DESC, t.id DESC LIMIT ?2",
    )?;
    let mut rows = statement
        .query_map(
            rusqlite::params![person_bytes, i64::try_from(limit).unwrap_or(i64::MAX)],
            |row| {
                Ok(TouchRow {
                    id: crate::id::get_id(row, 0)?,
                    kind_id: crate::id::get_id(row, 1)?,
                    kind: row.get(2)?,
                    starts: crate::clock::format_iso_ms(row.get::<_, i64>(3)?),
                    ends: row
                        .get::<_, Option<i64>>(4)?
                        .map(crate::clock::format_iso_ms),
                    offset_min: row.get(5)?,
                    place_id: crate::id::get_opt_id(row, 6)?,
                    notes: row.get(7)?,
                    people: Vec::new(),
                })
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut who = connection.prepare_cached(
        "SELECT e.id FROM edge w JOIN entity e ON e.id = w.to_id
          WHERE w.from_id = ?1 AND w.rel = 'with' ORDER BY e.title COLLATE NOCASE, e.id",
    )?;
    for row in &mut rows {
        let touch_bytes = crate::id::parse_id_bytes(&row.id)?;
        row.people = who
            .query_map([touch_bytes], |r| crate::id::get_id(r, 0))?
            .collect::<rusqlite::Result<_>>()?;
    }
    Ok(rows)
}

/// WHEN A PERSON WAS LAST CONTACTED, at read: the latest start, at or before `now`, of a touch
/// `with` them that is not in the trash. `None` when they never were.
///
/// # Errors
/// SQLite's refusal.
pub fn last_contacted(connection: &Connection, person: &str, now: &str) -> Result<Option<String>> {
    let person_bytes = crate::id::parse_id_bytes(person)?;
    let now_ms = crate::clock::parse_iso_ms(now).unwrap_or(i64::MAX);
    Ok(connection.query_row(
        "SELECT max(t.starts)
           FROM edge w JOIN activity t ON t.kind = 'touch' AND t.id = w.from_id
           JOIN entity te ON te.id = t.id AND te.deleted_at IS NULL
          WHERE w.to_id = ?1 AND w.rel = 'with' AND t.starts <= ?2",
        rusqlite::params![person_bytes, now_ms],
        |row| {
            Ok(row
                .get::<_, Option<i64>>(0)?
                .map(crate::clock::format_iso_ms))
        },
    )?)
}

/// A person whose cadence says they are due to hear from the member.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Due {
    pub person_id: String,
    pub person: String,
    pub cadence_days: i64,
    pub last_contacted: Option<String>,
    /// When they became due: the last touch plus the cadence, or, for someone never contacted,
    /// the day they were added plus it.
    pub due_at: String,
}

/// The people with a cadence who are due at `now`, most overdue first: the in-trash and the owner
/// are not asked about.
///
/// # Errors
/// SQLite's refusal.
pub fn due(connection: &Connection, now: &str) -> Result<Vec<Due>> {
    let now_ms = crate::clock::parse_iso_ms(now).unwrap_or(i64::MAX);
    let mut statement = connection.prepare_cached(
        "SELECT e.id, e.title, p.cadence_days, e.created_at,
                (SELECT max(t.starts) FROM edge w JOIN activity t ON t.kind = 'touch' AND t.id = w.from_id
                   JOIN entity te ON te.id = t.id AND te.deleted_at IS NULL
                  WHERE w.to_id = e.id AND w.rel = 'with' AND t.starts <= ?1)
           FROM person p JOIN entity e ON e.id = p.id
          WHERE p.cadence_days IS NOT NULL AND e.deleted_at IS NULL
            AND e.id IS NOT (SELECT self_id FROM vault)",
    )?;
    let rows = statement
        .query_map([now_ms], |row| {
            Ok((
                crate::id::get_id(row, 0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, i64>(3)?,
                row.get::<_, Option<i64>>(4)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut due: Vec<Due> = rows
        .into_iter()
        .filter_map(|(person_id, person, cadence_days, created_ms, last_ms)| {
            let since_ms = last_ms.unwrap_or(created_ms);
            let due_ms = since_ms.checked_add(cadence_days.checked_mul(86_400_000)?)?;
            (due_ms <= now_ms).then(|| Due {
                person_id,
                person,
                cadence_days,
                last_contacted: last_ms.map(crate::clock::format_iso_ms),
                due_at: crate::clock::format_iso_ms(due_ms),
            })
        })
        .collect();
    due.sort_by(|a, b| (&a.due_at, &a.person_id).cmp(&(&b.due_at, &b.person_id)));
    Ok(due)
}

/// The touch kinds the member has words for, in name order (what the logging sheet offers).
///
/// # Errors
/// SQLite's refusal.
pub fn kinds(connection: &Connection) -> Result<Vec<(String, String)>> {
    let mut statement = connection.prepare_cached(
        "SELECT e.id, e.title FROM grouping c JOIN entity e ON e.id = c.id
          WHERE c.kind = 'touch_kind' AND e.deleted_at IS NULL ORDER BY e.title COLLATE NOCASE, e.id",
    )?;
    Ok(statement
        .query_map([], |row| Ok((crate::id::get_id(row, 0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?)
}

#[must_use]
pub fn definitions() -> Vec<CommandDefinition> {
    vec![
        CommandDefinition::plain(
            "touch.add",
            "touch",
            concat!(
                r#"{
              "type": "object",
              "required": ["people", "kind"],
              "additionalProperties": false,
              "properties": {
                "id": { "type": "string", "minLength": 1 },
                "people": { "type": "array", "minItems": 1, "maxItems": 100,
                            "items": { "type": "string", "minLength": 1 } },
                "kind": { "type": "string", "minLength": 1, "maxLength": 100 },
                "starts": { "type": "string" },
                "ends": { "type": "string" },
                "offset_min": { "type": ["integer", "null"], "minimum": -1080, "maximum": 1080 },
                "place_id": { "type": "string", "minLength": 1 },
                "notes": { "type": "string" },
                "#,
                crate::commands::mention::pins_property!(),
                r#"
              }
            }"#
            ),
            Idempotency::Once,
            &[CommandCondition {
                predicate: "touch_is_with_live_people",
                check: pre_log,
            }],
            log,
        ),
        CommandDefinition::plain(
            "touch.edit",
            "touch",
            concat!(
                r#"{
              "type": "object",
              "required": ["id"],
              "additionalProperties": false,
              "properties": {
                "id": { "type": "string", "minLength": 1 },
                "kind": { "type": "string", "minLength": 1, "maxLength": 100 },
                "starts": { "type": "string" },
                "ends": { "type": ["string", "null"] },
                "offset_min": { "type": ["integer", "null"], "minimum": -1080, "maximum": 1080 },
                "place_id": { "type": ["string", "null"] },
                "append": { "type": "boolean" },
                "notes": { "type": ["string", "null"] },
                "#,
                crate::commands::mention::pins_property!(),
                r#",
                "people": { "type": "array", "maxItems": 100,
                            "items": { "type": "string", "minLength": 1 } },
                "expected_rev": { "type": "integer", "minimum": 0 }
              }
            }"#
            ),
            Idempotency::Idempotent,
            &[
                entity::STALE_GUARD[0],
                entity::STALE_GUARD[1],
                CommandCondition {
                    predicate: "touch_can_be_edited",
                    check: pre_edit,
                },
            ],
            edit,
        ),
    ]
}
