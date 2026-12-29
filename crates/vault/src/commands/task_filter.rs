//! `task_filter.create` and `task_filter.edit`: a saved filter over the open reminders.
//!
//! It names what it looks for and holds no reminder. `lists` and `tags` keep how many the member
//! chose, so a page can say that one is gone: the pick of a list in the trash waits for it, and
//! the pick of a purged one goes with it.

use serde_json::{Value as Json, json};

use crate::commands::entity::{lookup_live, name_refusal, rename};
use crate::commands::{CommandCondition, CommandCtx, CommandDefinition, Idempotency};
use crate::error::Result;
use crate::model::Kind;

fn picks_refusal(ctx: &CommandCtx<'_, '_>, field: &str, kind: Kind) -> Result<Option<String>> {
    for id in ctx
        .input
        .get(field)
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
        .filter_map(Json::as_str)
    {
        match lookup_live(ctx.connection(), id)? {
            Err(sentence) => return Ok(Some(sentence)),
            Ok(found) if found.kind != kind => {
                return Ok(Some(format!(
                    "“{}” is a {}, not a {}",
                    found.title,
                    found.kind.noun(),
                    kind.noun()
                )));
            }
            Ok(_) => {}
        }
    }
    Ok(None)
}

fn refusal(ctx: &CommandCtx<'_, '_>, own: Option<&str>) -> Result<Option<String>> {
    if let Some(title) = ctx.optional_str("title") {
        if title.trim().is_empty() {
            return Ok(Some("Enter a name for the filter.".to_owned()));
        }
        if let Some(sentence) = name_refusal(ctx.connection(), Kind::TaskFilter, title, own, None)?
        {
            return Ok(Some(sentence));
        }
    }
    if let Some(sentence) = picks_refusal(ctx, "lists", Kind::TaskList)? {
        return Ok(Some(sentence));
    }
    picks_refusal(ctx, "tags", Kind::Tag)
}

fn pre_create(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    refusal(ctx, None)
}

fn pre_edit(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let id = ctx.required_str("id")?;
    match lookup_live(ctx.connection(), id)? {
        Err(sentence) => Ok(Some(sentence)),
        Ok(found) if found.kind != Kind::TaskFilter => Ok(Some(format!(
            "“{}” is a {}, not a filter",
            found.title,
            found.kind.noun()
        ))),
        Ok(found) => refusal(ctx, Some(&found.id)),
    }
}

#[derive(serde::Deserialize)]
struct Input {
    id: Option<String>,
    title: Option<String>,
    inbox: Option<bool>,
    lists: Option<Vec<String>>,
    due: Option<String>,
    tags: Option<Vec<String>>,
    starred: Option<bool>,
    placed: Option<bool>,
    sort: Option<String>,
}

fn write_picks(
    ctx: &CommandCtx<'_, '_>,
    filter: [u8; 16],
    kind: Kind,
    count: &str,
    ids: Option<Vec<String>>,
) -> Result<()> {
    let Some(mut ids) = ids else {
        return Ok(());
    };
    ids.sort_unstable();
    ids.dedup();
    let connection = ctx.connection();
    connection.execute(
        "DELETE FROM task_filter_pick WHERE filter_id = ?1 AND pick_kind = ?2",
        rusqlite::params![filter, kind.as_str()],
    )?;
    let mut insert = connection.prepare_cached(
        "INSERT INTO task_filter_pick (filter_id, pick_id, pick_kind) VALUES (?1, ?2, ?3)",
    )?;
    for id in &ids {
        insert.execute(rusqlite::params![
            filter,
            crate::id::parse_id_bytes(id)?,
            kind.as_str()
        ])?;
    }
    connection.execute(
        &format!("UPDATE task_filter SET {count} = ?2 WHERE id = ?1"),
        rusqlite::params![filter, i64::try_from(ids.len()).unwrap_or(i64::MAX)],
    )?;
    Ok(())
}

/// A list or a tag merged into another leaves its filters to it.
///
/// # Errors
/// SQLite's refusal.
pub(super) fn repoint(
    ctx: &CommandCtx<'_, '_>,
    kind: Kind,
    loser: [u8; 16],
    winner: [u8; 16],
) -> Result<()> {
    let count = match kind {
        Kind::TaskList => "lists",
        Kind::Tag => "tags",
        _ => return Ok(()),
    };
    let connection = ctx.connection();
    let filters: Vec<String> = connection
        .prepare_cached("SELECT filter_id FROM task_filter_pick WHERE pick_id = ?1")?
        .query_map([loser], |row| crate::id::get_id(row, 0))?
        .collect::<rusqlite::Result<_>>()?;
    connection.execute(
        &format!(
            "UPDATE task_filter SET {count} = {count} - 1 WHERE id IN
               (SELECT filter_id FROM task_filter_pick WHERE pick_id = ?1
                INTERSECT SELECT filter_id FROM task_filter_pick WHERE pick_id = ?2)"
        ),
        rusqlite::params![loser, winner],
    )?;
    connection.execute(
        "UPDATE OR IGNORE task_filter_pick SET pick_id = ?2 WHERE pick_id = ?1",
        rusqlite::params![loser, winner],
    )?;
    for filter in &filters {
        ctx.touch(filter)?;
    }
    Ok(())
}

fn write(ctx: &CommandCtx<'_, '_>, id: &str, input: Input) -> Result<Json> {
    let id_bytes = crate::id::parse_id_bytes(id)?;
    ctx.connection().execute(
        "UPDATE task_filter
            SET inbox = COALESCE(?2, inbox), due = COALESCE(?3, due), starred = COALESCE(?4, starred),
                placed = COALESCE(?5, placed), sort = COALESCE(?6, sort)
          WHERE id = ?1",
        rusqlite::params![
            id_bytes,
            input.inbox,
            input.due,
            input.starred,
            input.placed,
            input.sort
        ],
    )?;
    write_picks(ctx, id_bytes, Kind::TaskList, "lists", input.lists)?;
    write_picks(ctx, id_bytes, Kind::Tag, "tags", input.tags)?;
    Ok(json!({ "id": id }))
}

fn create(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let input: Input = ctx.parse_input()?;
    let title = input.title.as_deref().unwrap_or_default().trim();
    let id = match input.id.as_deref() {
        Some(id) => {
            ctx.insert_entity_in(id, Kind::TaskFilter, title, None)?;
            id.to_owned()
        }
        None => ctx.insert_entity_under(Kind::TaskFilter, title, None)?,
    };
    ctx.connection().execute(
        "INSERT INTO task_filter (id) VALUES (?1)",
        [crate::id::parse_id_bytes(&id)?],
    )?;
    write(ctx, &id, input)
}

fn edit(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let mut input: Input = ctx.parse_input()?;
    let id = input.id.take().unwrap_or_default();
    if let Some(title) = input.title.as_deref() {
        rename(ctx, &id, title.trim())?;
    }
    ctx.touch(&id)?;
    write(ctx, &id, input)
}

macro_rules! schema {
    ($required:literal) => {
        concat!(
            r#"{
              "type": "object",
              "required": ["#,
            $required,
            r#"],
              "additionalProperties": false,
              "properties": {
                "id": { "type": "string", "minLength": 1 },
                "title": { "type": "string", "maxLength": 200 },
                "inbox": { "type": "boolean" },
                "lists": { "type": "array", "maxItems": 100,
                           "items": { "type": "string", "minLength": 1 } },
                "due": { "type": "string",
                         "enum": "#,
            crate::lookups::vocab_json!(task_filter_due),
            r#" },
                "tags": { "type": "array", "maxItems": 100,
                          "items": { "type": "string", "minLength": 1 } },
                "starred": { "type": "boolean" },
                "placed": { "type": "boolean" },
                "sort": { "type": "string", "enum": "#,
            crate::lookups::vocab_json!(task_filter_sort),
            r#" }
              }
            }"#
        )
    };
}

#[must_use]
pub fn definitions() -> Vec<CommandDefinition> {
    vec![
        CommandDefinition::plain(
            "task_filter.create",
            "task_filter",
            schema!(r#""title""#),
            Idempotency::Once,
            &[CommandCondition {
                predicate: "filter_has_a_free_name_and_live_choices",
                check: pre_create,
            }],
            create,
        ),
        CommandDefinition::plain(
            "task_filter.edit",
            "task_filter",
            schema!(r#""id""#),
            Idempotency::Idempotent,
            &[CommandCondition {
                predicate: "filter_is_live_and_so_are_its_choices",
                check: pre_edit,
            }],
            edit,
        ),
    ]
}
