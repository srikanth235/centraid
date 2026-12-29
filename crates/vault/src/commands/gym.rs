use std::collections::BTreeSet;

use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::health_log::instant as parse_instant_ms;
use super::{CommandCondition, CommandCtx, CommandDefinition, Idempotency, entity};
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
struct Exercise {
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

fn check(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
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
    let starts = if let Some(value) = input.starts.as_deref() {
        if entity::find(ctx.connection(), &input.id)?.is_some() {
            return Ok(Some("This workout is already saved.".into()));
        }
        let Some(starts) = parse_instant_ms(value) else {
            return Ok(Some("Choose when the workout started.".into()));
        };
        starts
    } else {
        use rusqlite::OptionalExtension;
        let start: Option<i64> = ctx
            .connection()
            .query_row(
                "SELECT a.starts FROM activity a JOIN entity e ON e.id=a.id
             WHERE a.id=?1 AND e.deleted_at IS NULL AND EXISTS (
               SELECT 1 FROM workout_exercise x WHERE x.workout_id=a.id)",
                [id],
                |row| row.get(0),
            )
            .optional()?;
        let Some(start) = start else {
            return Ok(Some("Choose a saved gym workout.".into()));
        };
        start
    };
    if let Some(end) = input.ends.as_deref() {
        if parse_instant_ms(end).is_none_or(|value| value < starts) {
            return Ok(Some("Choose a finish time at or after the start.".into()));
        }
        if !input
            .exercises
            .iter()
            .any(|exercise| exercise.sets.iter().any(|set| set.done))
        {
            return Ok(Some("Complete a set before finishing the workout.".into()));
        }
    }
    Ok(None)
}

fn save(ctx: &CommandCtx<'_, '_>) -> Result<Value> {
    let input: Session = ctx.parse_input()?;
    let id = parse_id_bytes(&input.id)?;
    if let Some(starts) = input.starts {
        let mut workout = json!({"id":input.id, "starts": starts, "type":"Strength"});
        for field in ["offset_min", "title", "ends"] {
            if let Some(value) = ctx.input.get(field) {
                workout[field] = value.clone();
            }
        }
        (ctx.apply)("workout.log", workout)?;
    } else {
        if let Some(end) = input.ends {
            (ctx.apply)("workout.edit", json!({"id":input.id, "ends":end}))?;
            ctx.end_quiet();
        }
        ctx.connection()
            .execute("DELETE FROM workout_exercise WHERE workout_id=?1", [id])?;
        ctx.touch(&input.id)?;
    }
    let mut statement = ctx.connection().prepare_cached(
        "INSERT INTO workout_exercise(workout_id,position,name,muscle,rest_s,sets)
         VALUES (?1,?2,?3,?4,?5,?6)",
    )?;
    for (index, exercise) in input.exercises.iter().enumerate() {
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
    super::health_log::saved(ctx, &input.id)
}

macro_rules! session_schema {
    ($fields:literal) => {
        concat!($fields,r#"
        "id":{"type":"string"},
        "ends":{"type":"string","pattern":"^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}(:[0-9]{2}(\\.[0-9]{1,3})?)?Z$"},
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
      }}"#)
    };
}

const ADD: &str = session_schema!(
    r#"{"type":"object","required":["id","starts","exercises"],"additionalProperties":false,"properties":{
  "starts":{"type":"string","pattern":"^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}(:[0-9]{2}(\\.[0-9]{1,3})?)?Z$"},
  "title":{"type":"string","maxLength":200},
  "offset_min":{"type":"integer","minimum":-1080,"maximum":1080},"#
);
const EDIT: &str = session_schema!(
    r#"{"type":"object","required":["id","expected_rev","exercises"],"additionalProperties":false,"properties":{
  "expected_rev":{"type":"integer","minimum":0},"#
);

pub fn definitions() -> Vec<CommandDefinition> {
    const VALID: CommandCondition = CommandCondition {
        predicate: "valid_gym_session",
        check,
    };
    vec![
        CommandDefinition::plain(
            "workout.add",
            "workout",
            ADD,
            Idempotency::Once,
            &[VALID],
            save,
        ),
        CommandDefinition::plain(
            "workout.save",
            "workout",
            EDIT,
            Idempotency::Idempotent,
            &[entity::STALE_GUARD[0], entity::STALE_GUARD[1], VALID],
            save,
        ),
    ]
}
