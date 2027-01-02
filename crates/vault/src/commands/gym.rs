use std::collections::BTreeSet;

use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::health_log::instant as parse_instant_ms;
use super::{CommandCondition, CommandCtx, entity};
use crate::error::Result;
use crate::id::parse_id_bytes;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Set {
    pub kg: Option<f64>,
    pub reps: Option<i64>,
    pub done: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Exercise {
    name: String,
    muscle: String,
    rest_s: i64,
    sets: Vec<Set>,
}

#[derive(Deserialize)]
struct Session {
    id: String,
    starts: Option<String>,
    ends: Option<String>,
    exercises: Vec<Exercise>,
}

pub(super) const VALID: CommandCondition = CommandCondition {
    predicate: "valid_gym_session",
    check,
};

fn check(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    const UNFINISHED: &str = "Complete a set before finishing the workout.";
    if ctx.input.get("exercises").is_none() {
        if ctx.command == "workout.edit" && ctx.optional_str("ends").is_some() {
            let unfinished: bool = ctx.connection().query_row(
                "SELECT count(*) > 0 AND max(json_extract(s.value,'$.done')) = 0
                 FROM workout_exercise x, json_each(x.sets) s WHERE x.workout_id = ?1",
                [parse_id_bytes(ctx.required_str("id")?)?],
                |row| row.get(0),
            )?;
            if unfinished {
                return Ok(Some(UNFINISHED.into()));
            }
        }
        return Ok(None);
    }
    let Ok(input) = ctx.parse_input::<Session>() else {
        return Ok(Some("Check each exercise and its sets.".into()));
    };
    let mut names = BTreeSet::new();
    for exercise in &input.exercises {
        let name = exercise.name.trim();
        if name.is_empty() || name.contains(char::is_control) {
            return Ok(Some("Give each exercise a name.".into()));
        }
        if !names.insert((name.to_ascii_lowercase(), &exercise.muscle)) {
            return Ok(Some("Add another set to the existing exercise.".into()));
        }
        if exercise
            .sets
            .iter()
            .any(|set| set.done && set.reps.is_none())
        {
            return Ok(Some("Enter the repetitions for each completed set.".into()));
        }
    }
    let id = parse_id_bytes(&input.id)?;
    let (starts, finished) = if let Some(value) = input.starts.as_deref() {
        if entity::find(ctx.connection(), &input.id)?.is_some() {
            return Ok(Some("This workout is already saved.".into()));
        }
        let Some(starts) = parse_instant_ms(value) else {
            return Ok(Some("Choose when the workout started.".into()));
        };
        (starts, false)
    } else {
        use rusqlite::OptionalExtension;
        let start: Option<(i64, bool)> = ctx
            .connection()
            .query_row(
                "SELECT a.starts,a.ends IS NOT NULL FROM activity a JOIN entity e ON e.id=a.id
             WHERE a.id=?1 AND e.deleted_at IS NULL AND EXISTS (
               SELECT 1 FROM workout_exercise x WHERE x.workout_id=a.id)",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let Some(start) = start else {
            return Ok(Some("Choose a saved gym workout.".into()));
        };
        start
    };
    if let Some(end) = input.ends.as_deref()
        && parse_instant_ms(end).is_none_or(|value| value < starts)
    {
        return Ok(Some("Choose a finish time at or after the start.".into()));
    }
    if (finished || input.ends.is_some())
        && !input
            .exercises
            .iter()
            .any(|exercise| exercise.sets.iter().any(|set| set.done))
    {
        return Ok(Some(UNFINISHED.into()));
    }
    Ok(None)
}

pub(super) fn save(ctx: &CommandCtx<'_, '_>, id: &str, exercises: &[Exercise]) -> Result<()> {
    let id = parse_id_bytes(id)?;
    if ctx.command == "workout.edit" {
        if ctx.input.get("ends").is_some() {
            ctx.end_quiet();
        }
        ctx.connection()
            .execute("DELETE FROM workout_exercise WHERE workout_id=?1", [id])?;
    }
    let mut statement = ctx.connection().prepare_cached(
        "INSERT INTO workout_exercise(workout_id,position,name,muscle,rest_s,sets)
         VALUES (?1,?2,?3,?4,?5,?6)",
    )?;
    for (index, exercise) in exercises.iter().enumerate() {
        let sets = json!(exercise.sets).to_string();
        statement.execute(params![
            id,
            index as i64,
            exercise.name.trim(),
            exercise.muscle,
            exercise.rest_s,
            sets
        ])?;
    }
    Ok(())
}

macro_rules! exercises_property {
    () => {
        r#"
        "exercises":{"type":"array","minItems":1,"maxItems":32,"items":{
          "type":"object","additionalProperties":false,"required":["name","muscle","rest_s","sets"],"properties":{
            "name":{"type":"string","maxLength":100},
            "muscle":{"enum":["Arms","Back","Chest","Core","Legs","Shoulders","Full body"]},
            "rest_s":{"type":"integer","minimum":0,"maximum":3600},
            "sets":{"type":"array","minItems":1,"maxItems":50,"items":{
              "type":"object","additionalProperties":false,"required":["done"],"properties":{
                "kg":{"type":["number","null"],"minimum":0,"maximum":100000},
                "reps":{"type":["integer","null"],"minimum":1,"maximum":100000},
                "done":{"type":"boolean"}
              }
            }}
          }
        }}
        "#
    };
}
pub(super) use exercises_property;
