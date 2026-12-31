use rusqlite::Connection;
use serde_json::{Value, json};

use super::{CommandCtx, CommandDefinition, Idempotency};
use crate::clock::format_iso_ms;
use crate::error::{Result, VaultError};

pub(super) fn saved(ctx: &CommandCtx<'_, '_>, id: &str) -> Result<Value> {
    Ok(json!({"id": id, "rev": crate::history::edit_version_after(ctx.connection(),id)?}))
}

pub(super) fn refuse(message: &str) -> VaultError {
    VaultError::Refused {
        sentence: message.into(),
    }
}

pub(super) fn new_id(ctx: &CommandCtx<'_, '_>, id: &str) -> Result<()> {
    if !crate::model::is_minted_id(id) {
        return Err(refuse("Start a new entry and try again."));
    }
    if super::entity::find(ctx.connection(), id)?.is_some() {
        return Err(refuse("This entry is already saved."));
    }
    Ok(())
}

pub(super) fn live(
    ctx: &CommandCtx<'_, '_>,
    id: &str,
    kind: crate::model::Kind,
) -> Result<[u8; 16]> {
    if !super::entity::find(ctx.connection(), id)?
        .is_some_and(|e| e.kind == kind && e.deleted_at.is_none())
    {
        return Err(refuse("Choose a saved entry in Health."));
    }
    crate::id::parse_id_bytes(id)
}

pub(super) fn instant(value: &str) -> Option<i64> {
    let civil = value.strip_suffix('Z')?;
    if !matches!(civil.len(), 16 | 19 | 21..=23)
        || civil.as_bytes().get(10) != Some(&b'T')
        || (civil.len() > 16 && civil.as_bytes().get(16) != Some(&b':'))
        || (civil.len() > 19
            && (civil.as_bytes()[19] != b'.'
                || !civil.as_bytes()[20..].iter().all(u8::is_ascii_digit)))
    {
        return None;
    }
    let wall = crate::time::zone::parse_wall_iso(civil)?;
    (wall.hour < 24 && wall.minute < 60 && wall.second < 60)
        .then(|| crate::time::zone::wall_epoch(wall))
}

pub(super) fn day(value: &str) -> bool {
    value.len() == 10 && crate::time::zone::parse_wall_iso(value).is_some()
}

pub(super) fn parse<T: serde::de::DeserializeOwned>(value: &Value) -> Result<T> {
    serde_json::from_value(value.clone())
        .map_err(|_| refuse("Check the details of this Health entry."))
}

pub fn column<T: serde::de::DeserializeOwned>(
    row: &rusqlite::Row<'_>,
    name: &str,
) -> rusqlite::Result<T> {
    let index = row.as_ref().column_index(name)?;
    serde_json::from_str(&row.get::<_, String>(index)?).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(
            index,
            rusqlite::types::Type::Text,
            Box::new(error),
        )
    })
}

fn write_record(bytes: &mut Vec<u8>, kind: &str, mut input: Value) -> Result<()> {
    if let Some(record) = input.as_object_mut() {
        record.retain(|_, value| !value.is_null());
    }
    serde_json::to_writer(&mut *bytes, &json!({"kind": kind, "input": input})).map_err(
        |source| VaultError::Json {
            context: "writing a Health entry".into(),
            source,
        },
    )?;
    bytes.push(b'\n');
    Ok(())
}

pub(crate) fn export(connection: &Connection) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut statement = connection.prepare(
        "SELECT a.id,e.title,a.starts,a.ends,a.offset_min,
         json_group_array(json_object('name',x.name,'muscle',x.muscle,'rest_s',x.rest_s,'sets',json(x.sets)) ORDER BY x.position)
         FROM activity a JOIN entity e ON e.id=a.id JOIN workout_exercise x ON x.workout_id=a.id
         WHERE e.deleted_at IS NULL AND a.kind='workout' GROUP BY a.id"
    )?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        let exercises: Value =
            serde_json::from_str(&row.get::<_, String>(5)?).map_err(|source| VaultError::Json {
                context: "reading gym sets".into(),
                source,
            })?;
        write_record(
            &mut bytes,
            "gym",
            json!({
                "id":crate::id::get_id(row,0)?,
                "title":row.get::<_,String>(1)?,
                "starts":format_iso_ms(row.get(2)?),
                "ends":row.get::<_,Option<i64>>(3)?.map(format_iso_ms),
                "offset_min":row.get::<_,Option<i64>>(4)?,
                "exercises":exercises
            }),
        )?;
    }

    let mut statement = connection.prepare(
        "SELECT m.id,e.title,m.low_at,
         (SELECT json_group_array(json_object('starts_on',p.starts_on,'dose',p.dose,'note',p.note,
             'rule',p.rule,'times',json(p.times),'supply',p.supply) ORDER BY p.starts_on)
          FROM medicine_plan p WHERE p.medicine_id=m.id) AS plans,
         (SELECT json_group_array(json_object('day',d.day,'slot',d.slot,'status',d.status,
             'at',strftime('%Y-%m-%dT%H:%M:%fZ',d.at/1000.0,'unixepoch')) ORDER BY d.day,d.slot)
          FROM medicine_dose d WHERE d.medicine_id=m.id) AS doses,
         EXISTS(SELECT 1 FROM reminder r WHERE r.entity_id=m.id AND r.offset_min<=0) AS alert
         FROM medicine m JOIN entity e ON e.id=m.id WHERE e.deleted_at IS NULL ORDER BY m.id",
    )?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        let record = super::medicine::Record {
            id: crate::id::get_id(row, 0)?,
            title: row.get(1)?,
            low_at: row.get(2)?,
            alert: row.get("alert")?,
            plans: column(row, "plans")?,
            doses: column(row, "doses")?,
        };
        write_record(&mut bytes, "medicine", json!(record))?;
    }

    let mut statement = connection.prepare(
        "SELECT c.id,c.day,c.bleeding,c.feelings,c.note FROM cycle_day c
         JOIN entity e ON e.id=c.id WHERE e.deleted_at IS NULL ORDER BY c.day",
    )?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        write_record(
            &mut bytes,
            "cycle",
            json!({
                "id":crate::id::get_id(row,0)?,
                "day":row.get::<_,String>(1)?,
                "bleeding":row.get::<_,String>(2)?,
                "feelings":column::<Vec<String>>(row,"feelings")?,
                "note":row.get::<_,Option<String>>(4)?
            }),
        )?;
    }

    let mut statement = connection.prepare(
        "SELECT f.id,e.title,f.day,f.meal,f.amount,f.kcal,f.protein_g,f.carbs_g,f.fat_g
         FROM food_entry f JOIN entity e ON e.id=f.id WHERE e.deleted_at IS NULL ORDER BY f.day,f.id",
    )?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        write_record(&mut bytes, "food", json!(super::food::Entry::of(row)?))?;
    }

    let mut statement = connection.prepare(
        "SELECT r.id,r.at,r.offset_min,r.context,CAST(r.value AS INTEGER)
         FROM reading r JOIN entity e ON e.id=r.id
         WHERE r.person_id=(SELECT self_id FROM vault WHERE id=1) AND r.metric='water_ml'
         AND e.deleted_at IS NULL ORDER BY r.at,r.id",
    )?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        write_record(
            &mut bytes,
            "water",
            json!({
                "id":crate::id::get_id(row,0)?,
                "at":format_iso_ms(row.get(1)?),
                "offset_min":row.get::<_,i64>(2)?,
                "size":row.get::<_,String>(3)?,
                "ml":row.get::<_,i64>(4)?
            }),
        )?;
    }
    Ok(bytes)
}

fn import(ctx: &CommandCtx<'_, '_>) -> Result<Value> {
    let command = match ctx.required_str("kind")? {
        "gym" if ctx.input["input"].get("exercises").is_some() => "workout.add",
        "cycle" => "cycle_day.add",
        "food" => "food_entry.add",
        "water" => "water.add",
        "medicine" => return parse::<super::medicine::Record>(&ctx.input["input"])?.create(ctx),
        _ => {
            return Err(VaultError::Refused {
                sentence: "Choose a Health entry from your export.".into(),
            });
        }
    };
    (ctx.apply)(command, ctx.input["input"].clone())
}

pub fn definitions() -> Vec<CommandDefinition> {
    vec![CommandDefinition::plain(
        "health.import",
        "health",
        r#"{"type":"object","required":["kind","input"],"additionalProperties":false,"properties":{
          "kind":{"enum":["gym","medicine","cycle","food","water"]},"input":{"type":"object"}
        }}"#,
        Idempotency::Once,
        &[],
        import,
    )]
}
