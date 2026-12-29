use rusqlite::Row;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{CommandCtx, CommandDefinition, Idempotency, entity, health_log};
use crate::error::Result;

pub(super) const MANUAL: &str = "water_ml";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sizes {
    pub glass_ml: i64,
    pub bottle_ml: i64,
}

pub const SIZES_SQL: &str = "SELECT coalesce((SELECT CAST(r.value AS INTEGER)
                      FROM reading r INDEXED BY water_by_size CROSS JOIN entity e ON e.id=r.id
                      WHERE r.person_id=v.self_id AND r.metric='water_ml'
                        AND r.context='glass' AND e.deleted_at IS NULL
                      ORDER BY r.at DESC,r.id DESC LIMIT 1),250) AS glass_ml,
            coalesce((SELECT CAST(r.value AS INTEGER)
                      FROM reading r INDEXED BY water_by_size CROSS JOIN entity e ON e.id=r.id
                      WHERE r.person_id=v.self_id AND r.metric='water_ml'
                        AND r.context='bottle' AND e.deleted_at IS NULL
                      ORDER BY r.at DESC,r.id DESC LIMIT 1),500) AS bottle_ml
     FROM vault v WHERE v.id=1 LIMIT 2";

impl Sizes {
    pub fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            glass_ml: row.get("glass_ml")?,
            bottle_ml: row.get("bottle_ml")?,
        })
    }
}

pub(super) fn invalid(ctx: &CommandCtx<'_, '_>, adding: bool) -> Result<Option<String>> {
    if let Some(person) = ctx.optional_str("person_id") {
        let owner: bool = ctx.connection().query_row(
            "SELECT self_id=?1 FROM vault WHERE id=1",
            [crate::id::parse_id_bytes(person)?],
            |row| row.get(0),
        )?;
        if !owner {
            return Ok(Some("You can log drinks only for yourself.".into()));
        }
    }
    if (adding || ctx.input.get("offset_min").is_some()) && !ctx.input["offset_min"].is_i64()
        || ctx
            .optional_str("at")
            .is_some_and(|at| health_log::instant(at).is_none())
    {
        return Ok(Some(
            "Choose a time and local offset for this drink.".into(),
        ));
    }
    if (adding || ctx.input.get("context").is_some())
        && !matches!(
            ctx.optional_str("context"),
            Some("glass" | "bottle" | "other")
        )
        || ctx.optional_str("sleep_on").is_some()
    {
        return Ok(Some("Choose a glass, a bottle or another amount.".into()));
    }
    if ctx.input["value"].as_f64().is_some_and(|v| v.fract() != 0.) {
        return Ok(Some("Enter the amount in whole millilitres.".into()));
    }
    Ok(None)
}

#[derive(Deserialize)]
struct Drink {
    id: String,
    at: String,
    offset_min: i64,
    size: String,
    ml: Option<i64>,
}

fn add(ctx: &CommandCtx<'_, '_>) -> Result<Value> {
    let drink: Drink = ctx.parse_input()?;
    health_log::new_id(ctx, &drink.id)?;
    if health_log::instant(&drink.at).is_none() {
        return Err(health_log::refuse("Choose a time for this drink."));
    }
    let ml = match drink.ml {
        Some(ml) => ml,
        None => {
            let sizes = ctx.connection().query_row(SIZES_SQL, [], Sizes::of)?;
            match drink.size.as_str() {
                "glass" => sizes.glass_ml,
                "bottle" => sizes.bottle_ml,
                _ => return Err(health_log::refuse("Enter the amount in millilitres.")),
            }
        }
    };
    (ctx.apply)(
        "reading.add",
        json!({
            "id":drink.id,"metric":MANUAL,"at":drink.at,"offset_min":drink.offset_min,
            "value":ml,"context":drink.size
        }),
    )?;
    let mut result = health_log::saved(ctx, &drink.id)?;
    result["ml"] = json!(ml);
    Ok(result)
}

fn change_visibility(ctx: &CommandCtx<'_, '_>) -> Result<Value> {
    let id = ctx.required_str("id")?;
    let key = crate::id::try_parse_id_bytes(id)
        .ok_or_else(|| health_log::refuse("Choose a drink in Water."))?;
    let water: bool = ctx.connection().query_row(
        "SELECT EXISTS(SELECT 1 FROM reading r JOIN vault v ON v.id=1 AND v.self_id=r.person_id
                       WHERE r.id=?1 AND r.metric='water_ml')",
        [key],
        |row| row.get(0),
    )?;
    if !water {
        return Err(health_log::refuse("Choose a drink in Water."));
    }
    let action = if ctx.command == "reading.remove" {
        "entity.trash"
    } else {
        "entity.restore"
    };
    (ctx.apply)(action, json!({"id":id}))?;
    health_log::saved(ctx, id)
}

pub fn definitions() -> Vec<CommandDefinition> {
    const VISIBILITY: &str = r#"{"type":"object","required":["id","expected_rev"],"additionalProperties":false,
             "properties":{
                "id":{"type":"string"},
                "expected_rev":{"type":"integer","minimum":0}
             }}"#;
    vec![
        CommandDefinition::plain(
            "reading.log",
            "reading",
            r#"{"type":"object","required":["id","at","offset_min","size"],"additionalProperties":false,
             "properties":{
                "id":{"type":"string"},
                "at":{"type":"string"},
                "offset_min":{"type":"integer","minimum":-1080,"maximum":1080},
                "size":{"enum":["glass","bottle","other"]},
                "ml":{"type":"integer","minimum":1,"maximum":1000000}
             }}"#,
            Idempotency::Once,
            &[],
            add,
        ),
        CommandDefinition::plain(
            "reading.remove",
            "reading",
            VISIBILITY,
            Idempotency::Once,
            &entity::STALE_GUARD,
            change_visibility,
        ),
        CommandDefinition::plain(
            "reading.restore",
            "reading",
            VISIBILITY,
            Idempotency::Once,
            &[entity::STALE_GUARD[1]],
            change_visibility,
        ),
    ]
}
