//! Park projections for the assistant-visible parts of text documents.

use serde_json::{Value, json};

use crate::native::door::Ran;
use crate::native::meta::{Kind, Via};
use crate::native::park::{Cx, ok, refused};
use crate::native::world::{Edge, Row, Val, World};

fn text<'a>(input: &'a Value, key: &str) -> Option<&'a str> {
    input.get(key).and_then(Value::as_str)
}

fn exact_keys(input: &Value, allowed: &[&str]) -> Result<(), String> {
    let object = input
        .as_object()
        .ok_or_else(|| "error: document input is not an object".to_owned())?;
    if let Some(key) = object.keys().find(|key| !allowed.contains(&key.as_str())) {
        return Err(format!("error: document input has no property {key}"));
    }
    Ok(())
}

pub(crate) fn create_text(world: &mut World, cx: &Cx, input: &Value) -> Result<Ran, String> {
    exact_keys(
        input,
        &["id", "title", "body_text", "media_type", "folder_id"],
    )?;
    let id = text(input, "id")
        .filter(|id| !id.trim().is_empty())
        .ok_or_else(|| "error: park cannot predict the id for a new document".to_owned())?;
    let title = text(input, "title")
        .ok_or_else(|| "error: document title is not text".to_owned())?
        .trim();
    if title.is_empty() {
        return Ok(refused(
            "document_has_a_name_words_within_budget_and_a_folder",
            "a document needs a name",
        ));
    }
    if title.chars().count() > 1000 {
        return Err("error: document title exceeds the command limit".to_owned());
    }
    if world.rows.keys().any(|(_, existing)| existing == id) {
        return Ok(refused(
            "document_can_be_created",
            "that id is already in use",
        ));
    }
    if input.get("body_text").is_some_and(|body| !body.is_string()) {
        return Err("error: document body_text is not text".to_owned());
    }
    if text(input, "body_text")
        .is_some_and(|body| body.len() > centraid_vault::commands::note::BODY_BUDGET_BYTES)
    {
        return Ok(refused(
            "document_has_a_name_words_within_budget_and_a_folder",
            "document words are over the in-place text budget",
        ));
    }
    let media_type = text(input, "media_type").unwrap_or("text/plain");
    if !matches!(media_type, "text/plain" | "text/markdown") {
        return Err("error: document media_type is unsupported".to_owned());
    }
    let folder_id = input.get("folder_id").and_then(Value::as_str);
    if input
        .get("folder_id")
        .is_some_and(|value| !value.is_null() && !value.is_string())
    {
        return Err("error: document folder_id is not text or null".to_owned());
    }
    if let Some(folder_id) = folder_id
        && world
            .rows
            .get(&(Kind::Folder, folder_id.to_owned()))
            .is_none_or(|folder| folder.trashed)
    {
        return Ok(refused(
            "document_has_a_name_words_within_budget_and_a_folder",
            "that folder is not here",
        ));
    }

    let mut row = Row {
        kind: Kind::Document,
        id: id.to_owned(),
        name: title.to_owned(),
        date: crate::native::world::local_stamp(&world.zone, &cx.now)
            .or_else(|| crate::native::dates::Stamp::parse(&cx.now)),
        fields: Default::default(),
        trashed: false,
        created: cx.now.clone(),
        updated: cx.now.clone(),
        extra: Default::default(),
    };
    row.fields.insert("starred", Val::Bool(false));
    world.rows.insert(row.key(), row);
    if let Some(folder_id) = folder_id {
        world.edges.push(Edge {
            from: (Kind::Folder, folder_id.to_owned()),
            to: (Kind::Document, id.to_owned()),
            via: Via::FolderColumn,
        });
        world.edges.sort();
        world.edges.dedup();
    }
    Ok(ok(json!({"id": id})))
}

pub(crate) fn edit(world: &mut World, cx: &Cx, input: &Value) -> Result<Ran, String> {
    exact_keys(input, &["id", "title", "body_text", "expected_rev"])?;
    let id = text(input, "id")
        .filter(|id| !id.is_empty())
        .ok_or_else(|| "error: document.edit needs id".to_owned())?;
    let body = input.get("body_text");
    if body.is_some_and(|body| !body.is_string()) {
        return Err("error: document body_text is not text".to_owned());
    }
    if let Some(body) = body.and_then(Value::as_str)
        && body.len() > centraid_vault::commands::note::BODY_BUDGET_BYTES
    {
        return Ok(refused(
            "document_is_live_text_and_words_within_budget",
            "document words are over the in-place text budget",
        ));
    }
    if body.is_some()
        && input
            .get("expected_rev")
            .and_then(Value::as_i64)
            .is_none_or(|revision| revision < 0)
    {
        return Err("error: document body edit needs its revision guard".to_owned());
    }
    let title = input.get("title");
    if title.is_some_and(|title| !title.is_string()) {
        return Err("error: document title is not text".to_owned());
    }
    let title = title.and_then(Value::as_str);
    if title.is_none() && body.is_none() {
        return Err("error: document.edit needs title or body_text".to_owned());
    }
    if title.is_some_and(|title| title.chars().count() > 1000) {
        return Err("error: document title exceeds the command limit".to_owned());
    }
    if title.is_some_and(|title| title.trim().is_empty()) {
        return Ok(refused(
            "document_is_live_text_and_words_within_budget",
            "a document needs a name",
        ));
    }
    let Some(row) = world.rows.get_mut(&(Kind::Document, id.to_owned())) else {
        return Ok(refused("entity_is_live", "that document is not here"));
    };
    if row.trashed {
        return Ok(refused("entity_is_live", "that document is not here"));
    }
    let changed_title = title.is_some_and(|title| row.name != title.trim());
    if let Some(title) = title {
        row.name = title.trim().to_owned();
    }
    // The body is intentionally never copied into the model-visible World. A changed body is
    // represented by the same visible document row and its new update instant.
    let changed = body.is_some() || changed_title;
    if changed {
        row.updated.clone_from(&cx.now);
    }
    Ok(ok(json!({"id": id, "changed": changed})))
}
