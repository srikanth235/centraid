use rusqlite::Connection;
use serde_json::{Value, json};

use super::{CommandCtx, CommandDefinition, Idempotency};
use crate::clock::format_iso_ms;
use crate::error::{Result, VaultError};

pub(super) fn saved(ctx: &CommandCtx<'_, '_>, id: &str) -> Result<Value> {
    Ok(json!({"id": id, "rev": crate::history::edit_version_after(ctx.connection(),id)?}))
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
    Ok(bytes)
}

fn import(ctx: &CommandCtx<'_, '_>) -> Result<Value> {
    let command = match ctx.required_str("kind")? {
        "gym" => "workout.add",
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
          "kind":{"enum":["gym"]},"input":{"type":"object"}
        }}"#,
        Idempotency::Once,
        &[],
        import,
    )]
}
