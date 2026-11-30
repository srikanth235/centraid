//! `task_list.section_*`: the headings inside a task list that group its tasks (O-13).
//!
//! A section is a `task_section` row, a child of its list: it goes with the list, an earlier
//! version of the list keeps its sections, and it is in no search or trash of its own. A task names
//! one with `section_id` (`task.add`, `task.edit`); removing a section leaves its tasks in the list
//! with none (the foreign key's `ON DELETE SET NULL`).

use rusqlite::OptionalExtension;
use serde_json::{Value as Json, json};

use crate::commands::entity::lookup_live;
use crate::commands::{CommandCondition, CommandCtx, CommandDefinition, Idempotency};
use crate::error::Result;
use crate::model::Kind;

/// The longest a section's heading may be: a size budget, kept here and not in a CHECK.
const TITLE_MAX: usize = 200;

fn live_list(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    Ok(
        match lookup_live(ctx.connection(), ctx.required_str("id")?)? {
            Err(sentence) => Some(sentence),
            Ok(found) if found.kind != Kind::TaskList => Some(format!(
                "“{}” is a {}, not a task list",
                found.title,
                found.kind.noun()
            )),
            Ok(_) => None,
        },
    )
}

fn title_refusal(ctx: &CommandCtx<'_, '_>) -> Option<String> {
    let title = ctx.input.get("title").and_then(Json::as_str)?.trim();
    if title.is_empty() {
        Some("a section needs a heading".to_owned())
    } else if title.chars().count() > TITLE_MAX {
        Some(format!(
            "a section's heading is at most {TITLE_MAX} characters"
        ))
    } else {
        None
    }
}

/// A sentence when `section_id` is not one of this list's.
fn own_refusal(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let Ok(section_bytes) = crate::id::parse_id_bytes(ctx.required_str("section_id")?) else {
        return Ok(Some("that section is not in this list".to_owned()));
    };
    let list: Option<String> = ctx
        .connection()
        .query_row(
            "SELECT list_id FROM task_section WHERE id = ?1",
            [section_bytes],
            |row| crate::id::get_id(row, 0),
        )
        .optional()?;
    Ok((list.as_deref() != Some(ctx.required_str("id")?))
        .then(|| "that section is not in this list".to_owned()))
}

fn pre_add(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    if let Some(sentence) = live_list(ctx)? {
        return Ok(Some(sentence));
    }
    if ctx.input.get("title").is_none() {
        return Ok(Some("a section needs a heading".to_owned()));
    }
    if let Some(sentence) = title_refusal(ctx) {
        return Ok(Some(sentence));
    }
    if let Some(id) = ctx.optional_str("section_id")
        && let Ok(bytes) = crate::id::parse_id_bytes(id)
    {
        let taken: bool = ctx.connection().query_row(
            "SELECT EXISTS (SELECT 1 FROM task_section WHERE id = ?1)",
            [bytes],
            |row| row.get(0),
        )?;
        if taken {
            return Ok(Some("a section with that id already exists".to_owned()));
        }
    }
    Ok(None)
}

fn pre_edit(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    if let Some(sentence) = live_list(ctx)? {
        return Ok(Some(sentence));
    }
    if let Some(sentence) = own_refusal(ctx)? {
        return Ok(Some(sentence));
    }
    Ok(title_refusal(ctx))
}

fn pre_remove(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    if let Some(sentence) = live_list(ctx)? {
        return Ok(Some(sentence));
    }
    own_refusal(ctx)
}

#[derive(serde::Deserialize)]
struct AddInput {
    id: String,
    section_id: Option<String>,
    title: String,
    position: Option<f64>,
}

/// Add a section, last in the list unless a position is given.
fn add(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let input: AddInput = ctx.parse_input()?;
    let section = input.section_id.unwrap_or_else(|| ctx.next_id());
    let section_bytes = crate::id::parse_id_bytes(&section)?;
    let list_bytes = crate::id::parse_id_bytes(&input.id)?;
    ctx.connection().execute(
        "INSERT INTO task_section (id, list_id, title, position, created_at, updated_at)
         VALUES (?1, ?2, ?3,
                 COALESCE(?4, (SELECT COALESCE(MAX(position), 0) + 1 FROM task_section WHERE list_id = ?2)),
                 ?5, ?5)",
        rusqlite::params![
            section_bytes,
            list_bytes,
            input.title.trim(),
            input.position,
            ctx.now_ms
        ],
    )?;
    Ok(json!({ "id": input.id, "section_id": section }))
}

#[derive(serde::Deserialize)]
struct EditInput {
    id: String,
    section_id: String,
    title: Option<String>,
    position: Option<f64>,
}

/// Rename or move a section within its list.
fn edit(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let input: EditInput = ctx.parse_input()?;
    let section_bytes = crate::id::parse_id_bytes(&input.section_id)?;
    ctx.connection().execute(
        "UPDATE task_section
            SET title = COALESCE(?2, title), position = COALESCE(?3, position), updated_at = ?4
          WHERE id = ?1
            AND (title IS NOT COALESCE(?2, title) OR position IS NOT COALESCE(?3, position))",
        rusqlite::params![
            section_bytes,
            input.title.as_deref().map(str::trim),
            input.position,
            ctx.now_ms
        ],
    )?;
    Ok(json!({ "id": input.id, "section_id": input.section_id }))
}

#[derive(serde::Deserialize)]
struct RemoveInput {
    id: String,
    section_id: String,
}

/// Remove a section; its tasks stay in the list with none.
fn remove(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let input: RemoveInput = ctx.parse_input()?;
    let section_bytes = crate::id::parse_id_bytes(&input.section_id)?;
    ctx.connection()
        .execute("DELETE FROM task_section WHERE id = ?1", [section_bytes])?;
    Ok(json!({ "id": input.id, "section_id": input.section_id }))
}

#[must_use]
pub fn definitions() -> Vec<CommandDefinition> {
    const ADD: &[CommandCondition] = &[CommandCondition {
        predicate: "task_list_is_live_and_the_section_has_a_heading",
        check: pre_add,
    }];
    const EDIT: &[CommandCondition] = &[CommandCondition {
        predicate: "task_list_is_live_and_holds_the_section",
        check: pre_edit,
    }];
    const REMOVE: &[CommandCondition] = &[CommandCondition {
        predicate: "task_list_is_live_and_holds_the_section",
        check: pre_remove,
    }];
    vec![
        CommandDefinition::plain(
            "task_list.section_add",
            "task_list",
            r#"{
              "type": "object",
              "required": ["id", "title"],
              "additionalProperties": false,
              "properties": {
                "id": { "type": "string", "minLength": 1, "description": "The task list." },
                "section_id": { "type": "string", "minLength": 1 },
                "title": { "type": "string", "maxLength": 200 },
                "position": { "type": "number" }
              }
            }"#,
            Idempotency::Once,
            ADD,
            add,
        ),
        CommandDefinition::plain(
            "task_list.section_edit",
            "task_list",
            r#"{
              "type": "object",
              "required": ["id", "section_id"],
              "additionalProperties": false,
              "properties": {
                "id": { "type": "string", "minLength": 1, "description": "The task list." },
                "section_id": { "type": "string", "minLength": 1 },
                "title": { "type": "string", "maxLength": 200 },
                "position": { "type": "number" }
              }
            }"#,
            Idempotency::Idempotent,
            EDIT,
            edit,
        ),
        CommandDefinition::plain(
            "task_list.section_remove",
            "task_list",
            r#"{
              "type": "object",
              "required": ["id", "section_id"],
              "additionalProperties": false,
              "properties": {
                "id": { "type": "string", "minLength": 1, "description": "The task list." },
                "section_id": { "type": "string", "minLength": 1 }
              }
            }"#,
            Idempotency::Idempotent,
            REMOVE,
            remove,
        ),
    ]
}
