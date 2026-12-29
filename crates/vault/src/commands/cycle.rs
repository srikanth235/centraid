use rusqlite::params;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{CommandCtx, CommandDefinition, Idempotency, entity, health_log};
use crate::error::Result;
use crate::model::Kind;

#[derive(Deserialize)]
struct Entry {
    id: String,
    day: String,
    bleeding: String,
    #[serde(default)]
    feelings: Vec<String>,
    note: Option<String>,
}

fn save(ctx: &CommandCtx<'_, '_>) -> Result<Value> {
    let entry: Entry = ctx.parse_input()?;
    if !health_log::day(&entry.day) {
        return Err(health_log::refuse("Choose a real day to record."));
    }
    let add = ctx.command == "cycle_day.add";
    let key = if add {
        health_log::new_id(ctx, &entry.id)?;
        crate::id::parse_id_bytes(&entry.id)?
    } else {
        health_log::live(ctx, &entry.id, Kind::CycleDay)?
    };
    let duplicate: bool = ctx.connection().query_row(
        "SELECT EXISTS(SELECT 1 FROM cycle_day WHERE day=?1 AND id<>?2)",
        params![entry.day, key],
        |row| row.get(0),
    )?;
    if duplicate {
        return Err(health_log::refuse(
            "Edit or restore the entry already saved for this day.",
        ));
    }
    if add {
        ctx.insert_entity_as(&entry.id, Kind::CycleDay, "")?;
    } else {
        ctx.touch(&entry.id)?;
    }
    ctx.connection().execute(
        "INSERT INTO cycle_day(id,day,bleeding,feelings,note) VALUES (?1,?2,?3,?4,?5)
         ON CONFLICT(id) DO UPDATE SET day=excluded.day,bleeding=excluded.bleeding,
         feelings=excluded.feelings,note=excluded.note",
        params![
            key,
            entry.day,
            entry.bleeding,
            json!(entry.feelings).to_string(),
            entry.note
        ],
    )?;
    health_log::saved(ctx, &entry.id)
}

macro_rules! schema{
    ($head:literal)=>{
        concat!($head,r#"
            "id":{"type":"string"},"day":{"type":"string"},
            "bleeding":{"enum":["none","light","medium","heavy"]},
            "feelings":{"type":"array","uniqueItems":true,"maxItems":8,
               "items":{"enum":["cramps","headache","tired","bloated","tender","calm","low","irritable"]}},
            "note":{"type":["string","null"],"maxLength":4096}
        }}"#)
    }
}

const ADD: &str = schema!(
    r#"{"type":"object","required":["id","day","bleeding"],"additionalProperties":false,"properties":{"#
);
const EDIT: &str = schema!(
    r#"{"type":"object","required":["id","day","bleeding","expected_rev"],"additionalProperties":false,"properties":{
    "expected_rev":{"type":"integer","minimum":0},"#
);

pub fn definitions() -> Vec<CommandDefinition> {
    vec![
        CommandDefinition::plain(
            "cycle_day.add",
            "cycle_day",
            ADD,
            Idempotency::Once,
            &[],
            save,
        ),
        CommandDefinition::plain(
            "cycle_day.edit",
            "cycle_day",
            EDIT,
            Idempotency::Idempotent,
            &entity::STALE_GUARD,
            save,
        ),
    ]
}
