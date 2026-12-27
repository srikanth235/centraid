//! `tag.add` and `tag.remove`: a member's word on anything.
//!
//! A tag is a `concept` of kind `tag`, minted by its label the first time it is used (its id is a
//! UUIDv7 like every row's; its `key` is the folded label, and `grouping(kind, key)` is what finds
//! it again), and a tagging is a `tagged` edge. Which kinds take a tag is the `edge_shape` table
//! (a `*` end is any linkable kind: a container, a concept, a chat or a reading takes none) and
//! the edge's own trigger refuses the rest; [`tag_refusal`] says it in a sentence first. A tag has a
//! name and nothing else.
//! Putting a word on an entity is not a change to the entity: nothing is touched, but the word
//! is part of the entity's search text, so it is re-indexed.

use rusqlite::{Connection, OptionalExtension};

use crate::commands::entity::{lookup_live, require};
use crate::commands::{CommandCondition, CommandCtx, CommandDefinition, Idempotency};
use crate::error::{Result, VaultError};
use crate::model::{Kind, Rel, fold_label};

/// The concept of this kind that a label's key names, if there is one.
pub(crate) fn find_concept(
    connection: &Connection,
    kind: Kind,
    label: &str,
) -> Result<Option<String>> {
    Ok(connection
        .query_row(
            "SELECT id FROM grouping WHERE kind = ?1 AND key = ?2",
            [kind.as_str(), fold_label(label).as_str()],
            |row| crate::id::get_id(row, 0),
        )
        .optional()?)
}

/// The concept of this kind that a member's label names, minted when it is new.
///
/// The one place a member's word becomes a row: a tag and a relation both come
/// through here, so "Road  Trip" and "road trip" are one concept.
pub(crate) fn ensure_concept(ctx: &CommandCtx<'_, '_>, kind: Kind, label: &str) -> Result<String> {
    let key = fold_label(label);
    if key.is_empty() {
        return Err(VaultError::InvalidInput {
            name: "label".to_owned(),
            detail: "a label needs at least one character".to_owned(),
        });
    }
    if !kind.is_concept() {
        return Err(VaultError::InvalidInput {
            name: "kind".to_owned(),
            detail: format!("a {} is not a word a member names", kind.noun()),
        });
    }
    if let Some(id) = find_concept(ctx.connection(), kind, label)? {
        return Ok(id);
    }
    let title = label.split_whitespace().collect::<Vec<_>>().join(" ");
    let id = ctx.insert_entity(kind, &title)?;
    let id_bytes = crate::id::parse_id_bytes(&id)?;
    ctx.connection().execute(
        "INSERT INTO grouping (is_label, id, kind, key) VALUES (1, ?1, ?2, ?3)",
        rusqlite::params![id_bytes, kind.as_str(), key.as_str()],
    )?;
    Ok(id)
}

/// A tag exists while something wears it: once the last tagging goes, so does the tag.
pub(crate) fn prune_unworn(ctx: &CommandCtx<'_, '_>, tag: &str) -> Result<()> {
    let tag_bytes = crate::id::parse_id_bytes(tag)?;
    let (alive, worn): (i64, i64) = ctx.connection().query_row(
        "SELECT (SELECT COUNT(*) FROM grouping WHERE id = ?1),
                (SELECT COUNT(*) FROM edge WHERE to_id = ?1 AND rel = 'tagged')",
        [tag_bytes],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    if alive > 0 && worn == 0 {
        crate::commands::entity::purge_one(ctx, tag, &mut Vec::new())?;
    }
    Ok(())
}

/// A sentence when a row of this kind takes no tag: no `edge_shape` row joins it to a tag, the
/// wildcard end being any linkable kind (`entity_kind.linkable`).
pub(crate) fn tag_refusal(connection: &Connection, kind: Kind) -> Result<Option<String>> {
    let takes: bool = connection.query_row(
        "SELECT EXISTS (
           SELECT 1 FROM edge_shape s JOIN entity_kind k ON k.code = ?1
            WHERE s.rel = ?2 AND s.to_kind = ?3
              AND (s.from_kind = k.code OR (s.from_kind = '*' AND k.linkable = 1)))",
        [kind.as_str(), Rel::Tagged.as_str(), Kind::Tag.as_str()],
        |row| row.get(0),
    )?;
    Ok((!takes).then(|| format!("a {} does not take a tag", kind.noun())))
}

/// A sentence when this entity cannot carry a tag: it is missing, in the trash, or is of a kind
/// that takes none.
pub(crate) fn pre_taggable(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    // A chip names a particular tag. Its label alone can now name a different one.
    // Undo of the last removal expects the label to be free. Typed words omit this guard.
    if let Some(expected) = ctx.input.get("expected_tag")
        && find_concept(ctx.connection(), Kind::Tag, ctx.required_str("label")?)?.as_deref()
            != expected.as_str()
    {
        return Ok(Some("That tag changed. Choose it again.".to_owned()));
    }
    ctx.check_each(|one| {
        let found = match lookup_live(one.connection(), one.required_str("id")?)? {
            Ok(found) => found,
            Err(sentence) => return Ok(Some(sentence)),
        };
        tag_refusal(one.connection(), found.kind)
    })
}

/// How a tagging came to be: a word in a note's text goes with the word, one put on by hand stays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tagging {
    ByHand,
    FromText,
    Off,
}

/// Put an edge of `tagged` from `id` to a concept, or take it away.
pub(crate) fn set_tagged(
    ctx: &CommandCtx<'_, '_>,
    id: &str,
    concept: &str,
    how: Tagging,
) -> Result<bool> {
    Ok(change_tagging(ctx, id, concept, how)?.is_some())
}

fn change_tagging(
    ctx: &CommandCtx<'_, '_>,
    id: &str,
    concept: &str,
    how: Tagging,
) -> Result<Option<Tagging>> {
    require(ctx.connection(), id)?;
    let id_bytes = crate::id::parse_id_bytes(id)?;
    let concept_bytes = crate::id::parse_id_bytes(concept)?;
    let connection = ctx.connection();
    let changed = if how == Tagging::Off {
        connection.query_row(
            "DELETE FROM edge WHERE from_id = ?1 AND rel = 'tagged' AND to_id = ?2 RETURNING from_text",
            rusqlite::params![id_bytes, concept_bytes],
            |row| Ok(if row.get::<_, bool>(0)? { Tagging::FromText } else { Tagging::ByHand }),
        ).optional()?
    } else {
        let inserted = connection.execute(
            "INSERT INTO edge (from_id, rel, to_id, created_at, from_text)
             VALUES (?1, 'tagged', ?2, ?3, ?4) ON CONFLICT DO NOTHING",
            rusqlite::params![
                id_bytes,
                concept_bytes,
                ctx.now_ms,
                how == Tagging::FromText
            ],
        )?;
        (inserted > 0).then_some(how)
    };
    if changed.is_none() && how == Tagging::ByHand {
        connection.execute(
            "UPDATE edge SET from_text = 0
              WHERE from_id = ?1 AND rel = 'tagged' AND to_id = ?2 AND from_text = 1",
            rusqlite::params![id_bytes, concept_bytes],
        )?;
    }
    if changed.is_some() {
        crate::index::queue_id(ctx.connection(), id)?;
        crate::commands::note::clear_teaching_starter(ctx, id)?;
    }
    Ok(changed)
}

#[derive(serde::Deserialize)]
struct AddTagInput {
    label: String,
}

/// The tag a label names, minted when it is new. A tag has a name and nothing else.
pub(crate) fn ensure_tag(ctx: &CommandCtx<'_, '_>, label: &str) -> Result<String> {
    ensure_concept(ctx, Kind::Tag, label)
}

fn add(ctx: &CommandCtx<'_, '_>) -> Result<serde_json::Value> {
    let input: AddTagInput = ctx.parse_input()?;
    let tag = ensure_tag(ctx, &input.label)?;
    let mut added_ids = Vec::new();
    for id in ctx.target_ids() {
        if set_tagged(ctx, &id, &tag, Tagging::ByHand)? {
            added_ids.push(id);
        }
    }
    Ok(serde_json::json!({ "tag": tag, "added": !added_ids.is_empty(), "changed_ids": added_ids }))
}

#[derive(serde::Deserialize)]
struct RemoveTagInput {
    label: String,
}

fn remove(ctx: &CommandCtx<'_, '_>) -> Result<serde_json::Value> {
    let input: RemoveTagInput = ctx.parse_input()?;
    let Some(tag) = find_concept(ctx.connection(), Kind::Tag, &input.label)? else {
        return Ok(serde_json::json!({ "tag": null, "removed": false, "changed_ids": [] }));
    };
    let mut removed_ids = Vec::new();
    let mut manual_ids = Vec::new();
    for id in ctx.target_ids() {
        if let Some(origin) = change_tagging(ctx, &id, &tag, Tagging::Off)? {
            if crate::commands::note::strike_tag(ctx, &id, &input.label)?
                && origin == Tagging::ByHand
            {
                manual_ids.push(id.clone());
            }
            removed_ids.push(id);
        }
    }
    prune_unworn(ctx, &tag)?;
    let mut output = serde_json::json!({ "tag": tag, "removed": !removed_ids.is_empty(), "changed_ids": removed_ids });
    if ctx.input.get("expected_tag").is_some() {
        output["tag_after"] =
            serde_json::json!(find_concept(ctx.connection(), Kind::Tag, &input.label)?);
    }
    if !manual_ids.is_empty() {
        output["manual_tag_ids"] = serde_json::json!(manual_ids);
    }
    Ok(output)
}

fn pre_label(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    Ok(fold_label(ctx.required_str("label")?)
        .is_empty()
        .then(|| "a tag needs a word".to_owned()))
}

const SCHEMA: &str = r#"{
  "type": "object",
  "required": ["label"],
  "anyOf": [{ "required": ["id"] }, { "required": ["ids"] }],
  "additionalProperties": false,
  "properties": {
    "id": { "type": "string", "minLength": 1 },
    "ids": { "type": "array", "minItems": 1, "maxItems": 500,
             "items": { "type": "string", "minLength": 1 } },
    "label": { "type": "string", "maxLength": 200 },
    "expected_tag": { "type": ["string", "null"], "minLength": 1 }
  }
}"#;

#[must_use]
pub fn definitions() -> Vec<CommandDefinition> {
    vec![
        CommandDefinition::plain(
            "tag.add",
            "tag",
            SCHEMA,
            Idempotency::Idempotent,
            &[
                CommandCondition {
                    predicate: "entity_takes_a_tag",
                    check: pre_taggable,
                },
                CommandCondition {
                    predicate: "label_is_a_word",
                    check: pre_label,
                },
            ],
            add,
        ),
        CommandDefinition::plain(
            "tag.remove",
            "tag",
            SCHEMA,
            Idempotency::Idempotent,
            &[CommandCondition {
                predicate: "entity_takes_a_tag",
                check: pre_taggable,
            }],
            remove,
        ),
    ]
}
