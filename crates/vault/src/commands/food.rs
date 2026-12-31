use rusqlite::{Row, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{CommandCtx, CommandDefinition, Idempotency, entity, health_log};
use crate::error::Result;
use crate::model::Kind;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct Entry {
    pub id: String,
    pub day: String,
    pub meal: String,
    pub title: String,
    pub amount: Option<String>,
    pub kcal: Option<f64>,
    pub protein_g: Option<f64>,
    pub carbs_g: Option<f64>,
    pub fat_g: Option<f64>,
}

impl Entry {
    pub fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: crate::id::get_id(row, row.as_ref().column_index("id")?)?,
            title: row.get("title")?,
            day: row.get("day")?,
            meal: row.get("meal")?,
            amount: row.get("amount")?,
            kcal: row.get("kcal")?,
            protein_g: row.get("protein_g")?,
            carbs_g: row.get("carbs_g")?,
            fat_g: row.get("fat_g")?,
        })
    }
}

fn save(ctx: &CommandCtx<'_, '_>) -> Result<Value> {
    let entry: Entry = ctx.parse_input()?;
    if !health_log::day(&entry.day) {
        return Err(health_log::refuse("Choose a real day for this meal."));
    }
    let title = entry.title.trim();
    if title.is_empty() {
        return Err(health_log::refuse("Enter a name for this food."));
    }
    let amount = entry
        .amount
        .as_deref()
        .map(str::trim)
        .filter(|a| !a.is_empty());
    let key = if ctx.command == "food_entry.add" {
        health_log::new_id(ctx, &entry.id)?;
        ctx.insert_entity_as(&entry.id, Kind::FoodEntry, title)?;
        crate::id::parse_id_bytes(&entry.id)?
    } else {
        let key = health_log::live(ctx, &entry.id, Kind::FoodEntry)?;
        ctx.touch(&entry.id)?;
        entity::rename(ctx, &entry.id, title)?;
        key
    };
    ctx.connection().execute(
        "INSERT INTO food_entry(id,day,meal,amount,kcal,protein_g,carbs_g,fat_g)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8)
         ON CONFLICT(id) DO UPDATE SET day=excluded.day,meal=excluded.meal,amount=excluded.amount,
         kcal=excluded.kcal,protein_g=excluded.protein_g,carbs_g=excluded.carbs_g,fat_g=excluded.fat_g",
        params![key,entry.day,entry.meal,amount,entry.kcal,entry.protein_g,entry.carbs_g,entry.fat_g],
    )?;
    health_log::saved(ctx, &entry.id)
}

macro_rules! schema {
    ($head:literal) => {
        concat!(
            $head,
            r#"
            "id":{"type":"string"},"day":{"type":"string"},
            "meal":{"enum":["breakfast","lunch","dinner","snacks"]},
            "title":{"type":"string","minLength":1,"maxLength":200},
            "amount":{"type":["string","null"],"maxLength":200},
            "kcal":{"type":"number","minimum":0,"maximum":1000000},
            "protein_g":{"type":"number","minimum":0,"maximum":1000000},
            "carbs_g":{"type":"number","minimum":0,"maximum":1000000},
            "fat_g":{"type":"number","minimum":0,"maximum":1000000}
        }}"#
        )
    };
}

const ADD: &str = schema!(
    r#"{"type":"object","required":["id","day","meal","title"],"additionalProperties":false,"properties":{"#
);
const EDIT: &str = schema!(
    r#"{"type":"object","required":["id","day","meal","title","expected_rev"],"additionalProperties":false,"properties":{
        "expected_rev":{"type":"integer","minimum":0},"#
);

pub fn definitions() -> Vec<CommandDefinition> {
    vec![
        CommandDefinition::plain(
            "food_entry.add",
            "food_entry",
            ADD,
            Idempotency::Once,
            &[],
            save,
        ),
        CommandDefinition::plain(
            "food_entry.edit",
            "food_entry",
            EDIT,
            Idempotency::Idempotent,
            &entity::STALE_GUARD,
            save,
        ),
    ]
}
