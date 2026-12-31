//! `container.add` and `container.edit`: notebooks, folders, albums, lists,
//! task lists and calendars.
//!
//! One table hosts all six and the item's own noun is its kind. A container's home is the one
//! every row has, `entity.parent_id` (a folder in a folder, a notebook in a notebook): which kind
//! goes inside which is `home_shape`. The preconditions say each refusal in a sentence first
//! ([`home_refusal`]); the database refuses the same rows.
//!
//! A list (a task list, or a list) and a calendar wear a colour of the eight-colour list palette and
//! an icon of a short curated set, both by key; `container.edit` sets or clears them and
//! `container.add` takes them at birth. A followed calendar's colour is a key of the palette
//! too (the party wheel) and is read, never refused, wherever it was stored.

use crate::commands::entity::{self, home_refusal, lookup_live, move_home, name_refusal};
use crate::commands::{CommandCondition, CommandCtx, CommandDefinition, Idempotency};
use crate::error::{Result, VaultError};
use crate::model::Kind;

pub use crate::lookups::PHONE_CALENDAR_COLORS;
pub const LIST_COLORS: [&str; crate::lookups::ListColor::ALL.len()] =
    crate::lookups::ListColor::CODES;

/// The icons a list or a calendar may wear: keys of `design/icons.toml`, curated to the ones that
/// read as a place to put things. A test holds every key in the file.
pub const LIST_ICONS: [&str; 32] = [
    "Beaker",
    "Bell",
    "Bolt",
    "Book",
    "Bookmark",
    "Calendar",
    "CalendarBlank",
    "Camera",
    "Cloud",
    "Coin",
    "Compass",
    "Flag",
    "Folder",
    "Gift",
    "Globe",
    "Gym",
    "Habit",
    "Heart",
    "Home",
    "Inbox",
    "Journal",
    "List",
    "MapPin",
    "Moon",
    "Mood",
    "Music",
    "Pin",
    "Plant",
    "Receipt",
    "Star",
    "Sun",
    "Users",
];

/// Whether a container of `kind` wears a colour and an icon of the palette.
const fn is_styled(kind: Kind) -> bool {
    matches!(kind, Kind::List | Kind::TaskList | Kind::Calendar)
}

/// The sentence refusing a colour or an icon a list or a calendar cannot wear.
fn style_refusal(input: &serde_json::Value, kind: Kind) -> Option<String> {
    if let Some(color) = input.get("color").and_then(serde_json::Value::as_str)
        && is_styled(kind)
        && !LIST_COLORS.contains(&color)
    {
        return Some(format!(
            "`{color}` is not one of the list colours: {}",
            LIST_COLORS.join(", ")
        ));
    }
    if let Some(icon) = input.get("icon").and_then(serde_json::Value::as_str) {
        if !is_styled(kind) {
            return Some(format!("a {} does not wear an icon", kind.noun()));
        }
        if !LIST_ICONS.contains(&icon) {
            return Some(format!("`{icon}` is not an icon a list can wear"));
        }
    }
    None
}

fn kind_of(word: &str) -> Result<Kind> {
    Kind::parse(word)
        .filter(|kind| kind.is_container())
        .ok_or_else(|| VaultError::InvalidInput {
            name: "kind".to_owned(),
            detail: format!(
                "`{word}` is not a notebook, folder, album, list, task list or calendar"
            ),
        })
}

fn parent_refusal(
    ctx: &CommandCtx<'_, '_>,
    kind: Kind,
    id: Option<&str>,
) -> Result<Option<String>> {
    home_refusal(ctx.connection(), kind, id, ctx.optional_str("parent_id"))
}

fn pre_create(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let kind = kind_of(ctx.required_str("kind")?)?;
    if ctx.required_str("title")?.trim().is_empty() {
        return Ok(Some(format!("Enter a name for the {}.", kind.noun())));
    }
    if let Some(sentence) = style_refusal(&ctx.input, kind) {
        return Ok(Some(sentence));
    }
    if let Some(sentence) = name_refusal(
        ctx.connection(),
        kind,
        ctx.required_str("title")?,
        None,
        Some(ctx.optional_str("parent_id")),
    )? {
        return Ok(Some(sentence));
    }
    parent_refusal(ctx, kind, None)
}

#[derive(serde::Deserialize)]
struct CreateContainerInput {
    id: Option<String>,
    kind: String,
    title: String,
    parent_id: Option<String>,
    color: Option<String>,
    icon: Option<String>,
    position: Option<f64>,
}

fn create(ctx: &CommandCtx<'_, '_>) -> Result<serde_json::Value> {
    let input: CreateContainerInput = ctx.parse_input()?;
    let kind = kind_of(&input.kind)?;
    let title = input.title.trim();
    let parent = input.parent_id.as_deref();
    let id = match input.id.as_deref() {
        Some(id) => {
            ctx.insert_entity_in(id, kind, title, parent)?;
            id.to_owned()
        }
        None => ctx.insert_entity_under(kind, title, parent)?,
    };
    let id_bytes = crate::id::parse_id_bytes(&id)?;
    let parent_bytes = crate::id::parse_opt_id_bytes(parent)?;
    ctx.connection().execute(
        "INSERT INTO grouping (id, kind, color, icon, position)
         VALUES (?1, ?2, ?3, ?6, COALESCE(?5,
           (SELECT COALESCE(MAX(c.position), 0) + 1 FROM grouping c JOIN entity e ON e.id = c.id
             WHERE c.kind = ?2 AND e.parent_id IS ?4)))",
        rusqlite::params![
            id_bytes,
            kind.as_str(),
            input.color,
            parent_bytes,
            input.position,
            input.icon,
        ],
    )?;
    Ok(serde_json::json!({ "id": id }))
}

fn pre_edit(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let found = match lookup_live(ctx.connection(), ctx.required_str("id")?)? {
        Ok(found) => found,
        Err(sentence) => return Ok(Some(sentence)),
    };
    if !found.kind.is_container() {
        return Ok(Some(format!("a {} is not a container", found.kind.noun())));
    }
    let style = ctx.input.get("color").is_some() || ctx.input.get("icon").is_some();
    let title = ctx.optional_str("title").map(str::trim);
    let parent = ctx.input.get("parent_id").map(serde_json::Value::as_str);
    if !style && title.is_none() && parent.is_none() && ctx.input.get("position").is_none() {
        return Ok(Some(
            "Choose a name or a position, or say a colour or an icon to set, or null to clear."
                .into(),
        ));
    }
    if style {
        if !is_styled(found.kind) {
            return Ok(Some(format!(
                "a {} wears no colour or icon of its own",
                found.kind.noun()
            )));
        }
        if let Some(sentence) = style_refusal(&ctx.input, found.kind) {
            return Ok(Some(sentence));
        }
    }
    if title == Some("") {
        return Ok(Some(format!("Enter a name for the {}.", found.kind.noun())));
    }
    if let Some(home) = parent
        && let Some(sentence) = home_refusal(ctx.connection(), found.kind, Some(&found.id), home)?
    {
        return Ok(Some(sentence));
    }
    if title.is_some() || parent.is_some() {
        return name_refusal(
            ctx.connection(),
            found.kind,
            title.unwrap_or(&found.title),
            Some(&found.id),
            parent,
        );
    }
    Ok(None)
}

#[derive(serde::Deserialize)]
struct EditContainerInput {
    id: String,
    title: Option<String>,
    #[serde(default, deserialize_with = "crate::commands::deserialize_patch")]
    parent_id: Option<Option<String>>,
    #[serde(default, deserialize_with = "crate::commands::deserialize_patch")]
    position: Option<Option<f64>>,
    #[serde(default, deserialize_with = "crate::commands::deserialize_patch")]
    color: Option<Option<String>>,
    #[serde(default, deserialize_with = "crate::commands::deserialize_patch")]
    icon: Option<Option<String>>,
}

fn edit(ctx: &CommandCtx<'_, '_>) -> Result<serde_json::Value> {
    let input: EditContainerInput = ctx.parse_input()?;
    let id = crate::id::parse_id_bytes(&input.id)?;
    let moved = if let Some(parent) = input.parent_id {
        move_home(ctx, &input.id, parent.as_deref())?
    } else {
        false
    };
    if let Some(title) = &input.title {
        entity::rename(ctx, &input.id, title.trim())?;
    }
    if moved || input.position.is_some() || input.color.is_some() || input.icon.is_some() {
        ctx.connection().execute(
            "UPDATE grouping SET
              color = CASE WHEN ?2 THEN ?3 ELSE color END,
              icon = CASE WHEN ?4 THEN ?5 ELSE icon END,
              position = CASE WHEN ?6 THEN COALESCE(?7,
                  (SELECT COALESCE(MAX(c.position), 0) + 1 FROM grouping c
                     JOIN entity e ON e.id = c.id
                    WHERE c.kind = grouping.kind AND c.id <> ?1
                      AND e.parent_id IS (SELECT parent_id FROM entity WHERE id = ?1)))
                ELSE position END
              WHERE id = ?1",
            rusqlite::params![
                id,
                input.color.is_some(),
                input.color.flatten(),
                input.icon.is_some(),
                input.icon.flatten(),
                moved || input.position.is_some(),
                input.position.flatten()
            ],
        )?;
        if !moved {
            ctx.touch(&input.id)?;
        }
    }
    entity::with_rev(ctx, &input.id, serde_json::json!({ "id": input.id }))
}

#[must_use]
pub fn definitions() -> Vec<CommandDefinition> {
    vec![
        CommandDefinition::plain(
            "container.add",
            "container",
            concat!(
                r#"{
              "type": "object",
              "required": ["kind", "title"],
              "additionalProperties": false,
              "properties": {
                "id": { "type": "string", "minLength": 1 },
                "kind": { "type": "string",
                          "enum": "#,
                crate::lookups::vocab_json!(container_kind),
                r#" },
                "title": { "type": "string", "maxLength": 1000 },
                "parent_id": { "type": ["string", "null"] },
                "color": { "type": ["string", "null"] },
                "icon": { "type": ["string", "null"] },
                "position": { "type": ["number", "null"] }
              }
            }"#
            ),
            Idempotency::Once,
            &[CommandCondition {
                predicate: "container_has_a_name_and_a_place",
                check: pre_create,
            }],
            create,
        ),
        CommandDefinition::plain(
            "container.edit",
            "container",
            r#"{
              "type": "object",
              "required": ["id"],
              "additionalProperties": false,
              "properties": {
                "id": { "type": "string", "minLength": 1 },
                "expected_rev": { "type": "integer", "minimum": 0 },
                "title": { "type": "string", "maxLength": 1000 },
                "color": { "type": ["string", "null"] },
                "icon": { "type": ["string", "null"] },
                "parent_id": { "type": ["string", "null"] },
                "position": { "type": ["number", "null"] }
              }
            }"#,
            Idempotency::Idempotent,
            &[
                entity::STALE_GUARD[0],
                entity::STALE_GUARD[1],
                CommandCondition {
                    predicate: "container_accepts_the_name_home_and_style",
                    check: pre_edit,
                },
            ],
            edit,
        ),
    ]
}
