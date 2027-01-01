//! `note.*`: a note's own verbs — create, edit, restore a version, its assets, a Markdown import
//! and export.
//!
//! A note is an entity of kind `note` whose words live on its kind row. Where it sits (its
//! notebook, or the top level) is its home, `entity.parent_id`, like every kind's: a note is made
//! in one (`parent_id` at create) and moved with the shared `entity.move`. Everything a member
//! does to a note that is not about its words goes through a shared verb: the trash
//! (`entity.trash`, `entity.restore`), a pin or star (`entity.star`/`pin`), a tag (`tag.add`), a
//! rename (`entity.retitle`), a link made by hand or an `about` (`link.add`, `edge.add`). What is
//! here is what only a note has: its words and format, its journal day, its assets.
//!
//! ## History is the commit door's
//!
//! An edit that changes a note keeps the note as it was (its words in `revision.body`, its title,
//! home, day and assets in `revision.state`, an asset's bytes as `revision_blob` slot
//! `asset:<id>`) without this file doing anything: the commit door writes every record's history
//! ([`crate::history`]). An editor's autosave is a quiet command (`Command::quiet`) and folds into
//! the version before it. An edit or a restore that lands on what is already there writes nothing,
//! because it changed nothing.
//!
//! ## The words are the source; `mention` is their compilation
//!
//! A note's `[[title]]` links are compiled at the commit door ([`crate::commands::mention`]), from every
//! kind's words alike; this file only names the pins an `@` pick brings (`mentions` on `note.add`
//! and `note.edit`).
//!
//! ## A journal entry is a note with a day
//!
//! `note.journal_on` (a date; none is an ordinary note). Being `about` the owner does not make a
//! note one, and an entry can be backdated. An entry may carry a `mood`, the member's own word;
//! an ordinary note has none, so clearing the day clears it.
//!
//! ## An asset is a child, not an item
//!
//! An image or file placed in the body is a `note_asset` row: in no list, search result or trash,
//! it goes with the note, and an earlier version keeps its own through history. A file the member
//! wants as an item is a document `attached` to the note instead.

use crate::portable::ArchivePaths;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use crate::commands::mention::{NAMED_BY, wikilinks};

use rusqlite::OptionalExtension;

use crate::commands::entity::{self, STALE_GUARD, home_refusal, lookup_live, with_rev};
use crate::commands::inline_tag;
use crate::commands::tag::{Tagging, set_tagged};
use crate::commands::{
    CommandCondition, CommandCtx, CommandDefinition, Idempotency, arrival, deserialize_patch,
};
use crate::error::{Result, VaultError};
use crate::model::Kind;

/// The most a note's words may weigh. The body is a column of a row that is read whole to index,
/// to preview and to snapshot, so a note this long is refused rather than bloating the file.
pub const BODY_BUDGET_BYTES: usize = 64 * 1024;

/// The most asset bytes one `note.export` archive holds (it is built in memory); a notebook with
/// more is exported by the whole-vault export, which streams.
pub const EXPORT_ASSET_BYTES: i64 = 64 * 1024 * 1024;

// ---------------------------------------------------------------------------
// Preconditions: each says in a sentence what the database would refuse too
// ---------------------------------------------------------------------------

fn body_refusal(ctx: &CommandCtx<'_, '_>) -> Option<String> {
    let body = ctx.optional_str("body")?;
    (body.len() > BODY_BUDGET_BYTES)
        .then(|| "That note is too long. Shorten it, or split it into two notes.".to_owned())
}

/// A sentence when `day` is not a calendar date (`note.journal_on`'s own check).
fn day_refusal(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let Some(day) = ctx.optional_str("journal_on") else {
        return Ok(None);
    };
    let valid: bool = ctx
        .connection()
        .query_row("SELECT date(?1) IS ?1", [day], |row| row.get(0))?;
    Ok((!valid).then(|| "Enter a real date, like 2026-03-01.".to_string()))
}

/// A live note: a trashed one is frozen, restore it first.
fn live_note(ctx: &CommandCtx<'_, '_>, key: &str) -> Result<std::result::Result<(), String>> {
    Ok(
        match lookup_live(ctx.connection(), ctx.required_str(key)?)? {
            Err(sentence) => Err(sentence),
            Ok(found) if found.kind != Kind::Note => Err(format!(
                "“{}” is a {}, not a note",
                found.title,
                found.kind.noun()
            )),
            Ok(_) => Ok(()),
        },
    )
}

/// A sentence when a stated mood is blank or the note would have no journal day to carry it.
fn mood_refusal(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let Some(mood) = ctx.input.get("mood").and_then(|mood| mood.as_str()) else {
        return Ok(None);
    };
    if mood.trim().is_empty() {
        return Ok(Some("a mood needs a word; clear it instead".to_owned()));
    }
    let day = match ctx.input.get("journal_on") {
        Some(day) => day.as_str().map(str::to_owned),
        None => match ctx.optional_str("id") {
            Some(id) => ctx
                .connection()
                .query_row(
                    "SELECT journal_on FROM note WHERE id = ?1",
                    [crate::id::parse_id_bytes(id)?],
                    |row| row.get(0),
                )
                .optional()?
                .flatten(),
            None => None,
        },
    };
    Ok(day
        .is_none()
        .then(|| "only a journal entry has a mood; give it a day first".to_owned()))
}

fn properties_refusal(ctx: &CommandCtx<'_, '_>) -> Option<String> {
    let val = ctx.input.get("properties")?;
    if !val.is_null() && !val.is_object() {
        return Some("note properties must be a JSON object".to_owned());
    }
    None
}

fn pre_create(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    if let Some(sentence) = body_refusal(ctx) {
        return Ok(Some(sentence));
    }
    if let Some(sentence) = day_refusal(ctx)? {
        return Ok(Some(sentence));
    }
    if let Some(sentence) = mood_refusal(ctx)? {
        return Ok(Some(sentence));
    }
    if let Some(sentence) = properties_refusal(ctx) {
        return Ok(Some(sentence));
    }
    home_refusal(
        ctx.connection(),
        Kind::Note,
        None,
        ctx.optional_str("parent_id"),
    )
}

fn pre_edit(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    if let Err(sentence) = live_note(ctx, "id")? {
        return Ok(Some(sentence));
    }
    if let Some(sentence) = body_refusal(ctx) {
        return Ok(Some(sentence));
    }
    if let Some(sentence) = day_refusal(ctx)? {
        return Ok(Some(sentence));
    }
    if let Some(sentence) = properties_refusal(ctx) {
        return Ok(Some(sentence));
    }
    mood_refusal(ctx)
}

fn pre_restore_version(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    if let Err(sentence) = live_note(ctx, "id")? {
        return Ok(Some(sentence));
    }
    let id_bytes = crate::id::parse_id_bytes(ctx.required_str("id")?)?;
    let held: i64 = ctx.connection().query_row(
        "SELECT COUNT(*) FROM revision WHERE entity_id = ?1 AND seq = ?2",
        rusqlite::params![id_bytes, ctx.input["seq"].as_i64()],
        |row| row.get(0),
    )?;
    Ok((held == 0).then(|| "That version is no longer here.".to_owned()))
}

// ---------------------------------------------------------------------------
// Create, edit, restore a version
// ---------------------------------------------------------------------------

/// What a new note is made of.
#[derive(Default)]
pub struct Founding<'a> {
    /// An id the phone minted, so a re-offered create is one note.
    pub id: Option<&'a str>,
    pub title: &'a str,
    pub body: &'a str,
    /// `markdown` (the default) or `plain`.
    pub format: Option<&'a str>,
    /// The notebook it is made in; none: the top level.
    pub parent_id: Option<&'a str>,
    /// Its day when it is a journal entry.
    pub journal_on: Option<&'a str>,
    /// An entry's mood, the member's own word; only with `journal_on`.
    pub mood: Option<&'a str>,
    /// Normalized source path from `note.import` to avoid duplicating edited imports.
    pub import_key: Option<&'a str>,
    /// Arbitrary YAML frontmatter properties stored as a JSON object.
    pub properties: Option<&'a serde_json::Value>,
}

/// Derive a note's `sort_title`: its title if non-empty, else the words of its body's first line
/// (bounded to 200 chars), else `"Untitled"`.
pub(crate) fn compute_sort_title(title: &str, body: &str) -> String {
    if !title.is_empty() {
        return title.to_owned();
    }
    let bounded: String = crate::rich_text::title_words(body)
        .chars()
        .take(200)
        .collect();
    if bounded.is_empty() {
        "Untitled".to_owned()
    } else {
        bounded
    }
}

/// Recompute and store `note.sort_title` from the current `(entity.title, note.body)`.
pub(crate) fn sync_sort_title(connection: &rusqlite::Connection, id: &str) -> Result<()> {
    let id_bytes = crate::id::parse_id_bytes(id)?;
    let pair: Option<(String, String)> = connection
        .query_row(
            "SELECT e.title, n.body FROM entity e JOIN note n ON n.id = e.id WHERE e.id = ?1",
            [id_bytes],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    if let Some((title, body)) = pair {
        let sort_title = compute_sort_title(&title, &body);
        connection.execute(
            "UPDATE note SET sort_title = ?2 WHERE id = ?1 AND sort_title <> ?2",
            rusqlite::params![id_bytes, sort_title],
        )?;
    }
    Ok(())
}

/// Found a note: the entity in its home, the kind row, and the mentions its words compile to.
///
/// The one place a note is born, so a command of another app that writes a note (a person's
/// journal entry, a task's memo) founds it the same way and then adds its own `about` edge.
pub fn found(ctx: &CommandCtx<'_, '_>, new: &Founding<'_>) -> Result<String> {
    let title = new.title.trim();
    let id = match new.id {
        Some(id) => {
            ctx.insert_entity_in(id, Kind::Note, title, new.parent_id)?;
            id.to_owned()
        }
        None => ctx.insert_entity_under(Kind::Note, title, new.parent_id)?,
    };
    let id_bytes = crate::id::parse_id_bytes(&id)?;
    let sort_title = compute_sort_title(title, new.body);
    let props_json = match new.properties {
        Some(val) => {
            if !val.is_object() {
                return Err(VaultError::InvalidInput {
                    name: "properties".to_owned(),
                    detail: "properties must be a JSON object".to_owned(),
                });
            }
            Some(val.to_string())
        }
        None => None,
    };
    ctx.connection().execute(
        "INSERT INTO note (id, body, format, teaching_starter, journal_on, sort_title, mood, import_key, properties)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        rusqlite::params![
            id_bytes,
            new.body,
            new.format.unwrap_or("markdown"),
            ctx.is_teaching_starter(),
            new.journal_on,
            sort_title,
            new.mood.map(str::trim),
            new.import_key,
            props_json,
        ],
    )?;
    crate::commands::mention::stage_item_pins(ctx, &id, Kind::Note)?;
    sync_tags(ctx, &id, new.body)?;
    Ok(id)
}

#[derive(serde::Deserialize)]
struct CreateInput {
    id: Option<String>,
    title: String,
    body: Option<String>,
    format: Option<String>,
    parent_id: Option<String>,
    journal_on: Option<String>,
    mood: Option<String>,
    properties: Option<serde_json::Value>,
}

fn create(ctx: &CommandCtx<'_, '_>) -> Result<serde_json::Value> {
    let input: CreateInput = ctx.parse_input()?;
    let id = found(
        ctx,
        &Founding {
            id: input.id.as_deref(),
            title: &input.title,
            body: input.body.as_deref().unwrap_or_default(),
            format: input.format.as_deref(),
            parent_id: input.parent_id.as_deref(),
            journal_on: input.journal_on.as_deref(),
            mood: input.mood.as_deref(),
            properties: input.properties.as_ref(),
            ..Founding::default()
        },
    )?;
    Ok(serde_json::json!({ "id": id }))
}

/// Set a note's words: the one path an edit takes.
/// Returns whether the words changed.
pub(crate) fn set_body(ctx: &CommandCtx<'_, '_>, id: &str, body: &str) -> Result<bool> {
    let id_bytes = crate::id::parse_id_bytes(id)?;
    let changed = ctx.connection().execute(
        "UPDATE note SET body = ?2 WHERE id = ?1 AND body <> ?2",
        rusqlite::params![id_bytes, body],
    )?;
    if changed > 0 {
        sync_sort_title(ctx.connection(), id)?;
        sync_tags(ctx, id, body)?;
    }
    Ok(changed > 0)
}

/// Every `#tag` in a note's text is a tagging, and one the text stops saying goes with it unless
/// the member put it on by hand. A tag nothing else wears then goes too, so a word typed letter by
/// letter leaves no stubs behind.
pub(crate) fn sync_tags(ctx: &CommandCtx<'_, '_>, id: &str, body: &str) -> Result<()> {
    let wanted: Vec<(String, String)> = inline_tag::labels(body)
        .into_iter()
        .map(|label| (crate::model::fold_label(&label), label))
        .collect();
    let id_bytes = crate::id::parse_id_bytes(id)?;
    let held: Vec<(String, String, bool)> = ctx
        .connection()
        .prepare_cached(
            "SELECT c.id, c.key, t.from_text
               FROM edge t JOIN grouping c ON c.id = t.to_id AND c.kind = 'tag'
              WHERE t.from_id = ?1 AND t.rel = 'tagged'",
        )?
        .query_map([id_bytes], |row| {
            Ok((
                crate::id::get_id(row, 0)?,
                row.get::<_, String>(1)?,
                row.get(2)?,
            ))
        })?
        .collect::<rusqlite::Result<_>>()?;
    for (concept, key, from_text) in &held {
        if *from_text && !wanted.iter().any(|(wanted_key, _)| wanted_key == key) {
            set_tagged(ctx, id, concept, Tagging::Off)?;
            crate::commands::tag::prune_unworn(ctx, concept)?;
        }
    }
    for (key, label) in &wanted {
        if !held.iter().any(|(_, held_key, _)| held_key == key) {
            let concept = crate::commands::tag::ensure_tag(ctx, label)?;
            set_tagged(ctx, id, &concept, Tagging::FromText)?;
        }
    }
    Ok(())
}

/// A tag taken off note `id` by hand goes from its text too, or the next save would put it back.
pub(crate) fn strike_tag(ctx: &CommandCtx<'_, '_>, id: &str, label: &str) -> Result<bool> {
    let id_bytes = crate::id::parse_id_bytes(id)?;
    let body: Option<String> = ctx
        .connection()
        .query_row("SELECT body FROM note WHERE id = ?1", [id_bytes], |row| {
            row.get(0)
        })
        .optional()?;
    let Some(body) = body else { return Ok(false) };
    let changed = set_body(ctx, id, &inline_tag::retag(&body, label, None))?;
    if changed {
        ctx.touch(id)?;
    }
    Ok(changed)
}

/// Every note wearing tag `tag` has its `#label` written as `to` (or taken out when `to` is `None`):
/// the words a rename, a merge or a delete of the tag changes in the notes that say it.
pub(crate) fn retag_notes(
    ctx: &CommandCtx<'_, '_>,
    tag: &str,
    label: &str,
    to: Option<&str>,
) -> Result<()> {
    let tag_bytes = crate::id::parse_id_bytes(tag)?;
    let notes: Vec<(String, String)> = ctx
        .connection()
        .prepare_cached(
            "SELECT n.id, n.body FROM edge t JOIN note n ON n.id = t.from_id
              WHERE t.to_id = ?1 AND t.rel = 'tagged'",
        )?
        .query_map([tag_bytes], |row| {
            Ok((crate::id::get_id(row, 0)?, row.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    for (id, body) in notes {
        if set_body(ctx, &id, &inline_tag::retag(&body, label, to))? {
            ctx.touch(&id)?;
        }
    }
    Ok(())
}

/// A real saved change turns a teaching note into the member's content. No-op edits preserve its
/// marker, and the marker update is part of the same history-tracked command.
pub(crate) fn clear_teaching_starter(ctx: &CommandCtx<'_, '_>, id: &str) -> Result<()> {
    let id_bytes = crate::id::parse_id_bytes(id)?;
    let cleared = ctx.connection().execute(
        "UPDATE note SET teaching_starter = 0 WHERE id = ?1 AND teaching_starter = 1",
        [id_bytes],
    )?;
    if cleared > 0 {
        ctx.stamp_first_member_item()?;
    }
    Ok(())
}

#[derive(serde::Deserialize)]
struct EditInput {
    id: String,
    body: Option<String>,
    format: Option<String>,
    title: Option<String>,
    /// Absent: leave the day; `null`: an ordinary note again; a date: a journal entry on it.
    #[serde(default, deserialize_with = "deserialize_patch")]
    journal_on: Option<Option<String>>,
    /// Absent: leave it; `null`: clear it; a word: the entry's mood.
    #[serde(default, deserialize_with = "deserialize_patch")]
    mood: Option<Option<String>>,
    /// Absent: leave them; `null`: clear them; object: replace frontmatter properties.
    #[serde(default, deserialize_with = "deserialize_patch")]
    properties: Option<Option<serde_json::Value>>,
}

/// `note.edit`: the words, the format, the title, the journal day. A title goes through the one
/// rename path, so the mentions waiting for the new title resolve.
fn edit(ctx: &CommandCtx<'_, '_>) -> Result<serde_json::Value> {
    let input: EditInput = ctx.parse_input()?;
    let id_bytes = crate::id::parse_id_bytes(&input.id)?;
    let mut changed = false;
    if let Some(body) = input.body.as_deref() {
        changed |= set_body(ctx, &input.id, body)?;
    }
    crate::commands::mention::stage_item_pins(ctx, &input.id, Kind::Note)?;
    if let Some(format) = input.format.as_deref() {
        changed |= ctx.connection().execute(
            "UPDATE note SET format = ?2 WHERE id = ?1 AND format <> ?2",
            rusqlite::params![id_bytes, format],
        )? > 0;
    }
    if let Some(day) = &input.journal_on {
        // An ordinary note has no mood: clearing the day clears it in the same statement.
        changed |= ctx.connection().execute(
            "UPDATE note SET journal_on = ?2, mood = CASE WHEN ?2 IS NULL THEN NULL ELSE mood END
              WHERE id = ?1 AND journal_on IS NOT ?2",
            rusqlite::params![id_bytes, day],
        )? > 0;
    }
    if let Some(mood) = &input.mood {
        changed |= ctx.connection().execute(
            "UPDATE note SET mood = ?2 WHERE id = ?1 AND mood IS NOT ?2",
            rusqlite::params![id_bytes, mood.as_deref().map(str::trim)],
        )? > 0;
    }
    if let Some(properties) = &input.properties {
        let serialized = match properties {
            Some(val) => {
                if !val.is_object() {
                    return Err(VaultError::InvalidInput {
                        name: "properties".to_owned(),
                        detail: "properties must be a JSON object".to_owned(),
                    });
                }
                Some(val.to_string())
            }
            None => None,
        };
        changed |= ctx.connection().execute(
            "UPDATE note SET properties = ?2 WHERE id = ?1 AND properties IS NOT ?2",
            rusqlite::params![id_bytes, serialized],
        )? > 0;
    }
    if let Some(title) = input.title.as_deref() {
        changed |= entity::rename(ctx, &input.id, title.trim())?;
    }
    if changed {
        clear_teaching_starter(ctx, &input.id)?;
    }
    with_rev(ctx, &input.id, serde_json::json!({ "id": input.id }))
}

#[derive(serde::Deserialize)]
struct ItemInput {
    id: String,
    items: Vec<String>,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ItemError {
    #[error("That item is already on the note.")]
    Duplicate(String),
    #[error("That item is not on the note.")]
    Missing(String),
    #[error("Choose one or more items on the note.")]
    Invalid,
    #[error("That note is too long. Shorten it, or split it into two notes.")]
    TooLong,
}

fn item_label(line: &str) -> &str {
    let line = line.trim_start();
    ["- [ ] ", "- [x] ", "- [X] ", "- ", "* "]
        .into_iter()
        .find_map(|marker| line.strip_prefix(marker))
        .unwrap_or(line)
}

pub fn patched_body(
    body: &str,
    command: &str,
    items: &[String],
) -> std::result::Result<String, ItemError> {
    if items.is_empty() || items.len() > 512 {
        return Err(ItemError::Invalid);
    }
    let mut wanted = BTreeMap::new();
    let mut bytes = 0;
    for item in items {
        let item = item.trim();
        bytes += item.len();
        if bytes > BODY_BUDGET_BYTES {
            return Err(ItemError::TooLong);
        }
        if item.is_empty() {
            return Err(ItemError::Invalid);
        }
        if wanted.insert(item.to_lowercase(), item).is_some() {
            return Err(ItemError::Duplicate(item.to_owned()));
        }
    }
    let updated = match command {
        "note.append" => {
            let mut checklist = false;
            for line in body.lines() {
                let key = item_label(line).trim().to_lowercase();
                if let Some(&item) = wanted.get(&key) {
                    return Err(ItemError::Duplicate(item.to_owned()));
                }
                checklist |= ["- [ ] ", "- [x] ", "- [X] "]
                    .iter()
                    .any(|prefix| line.trim_start().starts_with(prefix));
            }
            let mut text = body.to_owned();
            for item in items {
                if !text.is_empty() && !text.ends_with('\n') {
                    text.push('\n');
                }
                if checklist {
                    text.push_str("- [ ] ");
                }
                text.push_str(item.trim());
            }
            text
        }
        "note.remove_item" | "note.toggle_item" => {
            let mut lines = Vec::new();
            for line in body.split('\n') {
                let label = item_label(line);
                if wanted.remove(&label.trim().to_lowercase()).is_none() {
                    lines.push(line.to_owned());
                } else if command == "note.toggle_item" {
                    let trimmed = line.trim_start();
                    let indent = &line[..line.len() - trimmed.len()];
                    let mark = if trimmed.starts_with("- [x] ") || trimmed.starts_with("- [X] ") {
                        ' '
                    } else {
                        'x'
                    };
                    lines.push(format!("{indent}- [{mark}] {label}"));
                }
            }
            if let Some(&item) = wanted.values().next() {
                return Err(ItemError::Missing(item.to_owned()));
            }
            lines.join("\n")
        }
        _ => return Err(ItemError::Invalid),
    };
    if updated.len() > BODY_BUDGET_BYTES {
        return Err(ItemError::TooLong);
    }
    Ok(updated)
}

fn update_items(ctx: &CommandCtx<'_, '_>) -> Result<serde_json::Value> {
    let input: ItemInput = ctx.parse_input()?;
    let body: String = ctx.connection().query_row(
        "SELECT body FROM note WHERE id = ?1",
        [crate::id::parse_id_bytes(&input.id)?],
        |row| row.get(0),
    )?;
    let updated = patched_body(&body, ctx.command, &input.items).map_err(|error| {
        VaultError::InvalidInput {
            name: ctx.command.to_owned(),
            detail: error.to_string(),
        }
    })?;
    let mut edit = serde_json::json!({"id":input.id, "body":updated});
    if let Some(rev) = ctx.input.get("expected_rev") {
        edit["expected_rev"] = rev.clone();
    }
    (ctx.apply)("note.edit", edit)
}

#[derive(serde::Deserialize)]
struct RestoreVersionInput {
    id: String,
    seq: Option<i64>,
}

fn restore_version(ctx: &CommandCtx<'_, '_>) -> Result<serde_json::Value> {
    let input: RestoreVersionInput = ctx.parse_input()?;
    // The words and assets of the version: one path with every other restore
    // (`history.restore_version`), limited to the content. What it replaces is kept as a version
    // by the commit door.
    let restored = crate::history::restore_version(
        ctx,
        &input.id,
        input.seq.unwrap_or_default(),
        crate::history::Scope::Content,
    )?
    .is_some_and(|restored| restored.restored);
    Ok(serde_json::json!({ "id": input.id, "restored": restored }))
}

// ---------------------------------------------------------------------------
// Assets
// ---------------------------------------------------------------------------

fn pre_asset_add(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    if let Err(sentence) = live_note(ctx, "id")? {
        return Ok(Some(sentence));
    }
    for (key, what) in [
        ("name", "a name"),
        ("media_type", "what kind of file it is"),
    ] {
        if ctx.required_str(key)?.trim().is_empty() {
            return Ok(Some(format!("an attachment needs {what}")));
        }
    }
    super::blob::bytes_refusal(ctx, ctx.required_str("blob")?)
}

/// Put bytes the store holds in a note's body as an asset, last in order.
fn add_asset(
    ctx: &CommandCtx<'_, '_>,
    note: &str,
    id: &str,
    (hash, name, media_type): (&str, &str, &str),
) -> Result<()> {
    let store = ctx.blobs().ok_or_else(|| VaultError::Invariant {
        context: "a precondition said the vault had a content store".to_owned(),
    })?;
    let size = store.size(hash)?;
    crate::blob::stage(
        ctx.connection(),
        hash,
        i64::try_from(size).unwrap_or(i64::MAX),
    )?;
    let id_bytes = crate::id::parse_id_bytes(id)?;
    let note_bytes = crate::id::parse_id_bytes(note)?;
    let hash_bytes = crate::blob::require_hash("blob", hash)?;
    ctx.connection().execute(
        "INSERT INTO note_asset (id, note_id, blob, name, media_type, position)
         VALUES (?1, ?2, ?3, ?4, ?5,
                 (SELECT COALESCE(MAX(position), 0) + 1 FROM note_asset WHERE note_id = ?2))",
        rusqlite::params![
            id_bytes,
            note_bytes,
            hash_bytes.as_slice(),
            name.trim(),
            media_type.trim()
        ],
    )?;
    Ok(())
}

#[derive(serde::Deserialize)]
struct AssetAddInput {
    id: String,
    blob: String,
    name: String,
    media_type: String,
}

fn asset_add(ctx: &CommandCtx<'_, '_>) -> Result<serde_json::Value> {
    let input: AssetAddInput = ctx.parse_input()?;
    let asset = ctx.next_id();
    add_asset(
        ctx,
        &input.id,
        &asset,
        (&input.blob, &input.name, &input.media_type),
    )?;
    clear_teaching_starter(ctx, &input.id)?;
    with_rev(
        ctx,
        &input.id,
        serde_json::json!({ "id": input.id, "asset_id": asset }),
    )
}

/// A sentence when `asset` is not one of this note's.
fn asset_refusal(ctx: &CommandCtx<'_, '_>, asset: &str) -> Result<Option<String>> {
    let asset_bytes = crate::id::parse_id_bytes(asset)?;
    let note_bytes = crate::id::parse_id_bytes(ctx.required_str("id")?)?;
    let own: bool = ctx.connection().query_row(
        "SELECT EXISTS (SELECT 1 FROM note_asset WHERE id = ?1 AND note_id = ?2)",
        rusqlite::params![asset_bytes, note_bytes],
        |row| row.get(0),
    )?;
    Ok((!own).then(|| "that file is not in this note".to_owned()))
}

fn pre_asset_remove(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    if let Err(sentence) = live_note(ctx, "id")? {
        return Ok(Some(sentence));
    }
    asset_refusal(ctx, ctx.required_str("asset_id")?)
}

fn asset_remove(ctx: &CommandCtx<'_, '_>) -> Result<serde_json::Value> {
    let id = ctx.required_str("id")?;
    let asset = ctx.required_str("asset_id")?;
    let asset_bytes = crate::id::parse_id_bytes(asset)?;
    let blob: String = ctx.connection().query_row(
        "SELECT blob FROM note_asset WHERE id = ?1",
        [asset_bytes],
        |row| Ok(crate::blob::encode_hash(&row.get::<_, Vec<u8>>(0)?)),
    )?;
    ctx.connection()
        .execute("DELETE FROM note_asset WHERE id = ?1", [asset_bytes])?;
    let body: String = ctx.connection().query_row(
        "SELECT body FROM note WHERE id = ?1",
        [crate::id::parse_id_bytes(id)?],
        |row| row.get(0),
    )?;
    if let Some(body) = crate::rich_text::edit::without_asset(&body, asset) {
        set_body(ctx, id, &body)?;
    }
    clear_teaching_starter(ctx, id)?;
    // The bytes are not released here: the version the commit door keeps of the note as it was
    // names them (`revision_blob`, slot `asset:<id>`), and they go when that version does.
    Ok(serde_json::json!({ "id": id, "blob": blob }))
}

fn pre_asset_reorder(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    if let Err(sentence) = live_note(ctx, "id")? {
        return Ok(Some(sentence));
    }
    let listed: Vec<&str> = ctx.input["order"]
        .as_array()
        .map(|items| items.iter().filter_map(serde_json::Value::as_str).collect())
        .unwrap_or_default();
    let note_bytes = crate::id::parse_id_bytes(ctx.required_str("id")?)?;
    let held: BTreeSet<String> = ctx
        .connection()
        .prepare_cached("SELECT id FROM note_asset WHERE note_id = ?1")?
        .query_map([note_bytes], |row| crate::id::get_id(row, 0))?
        .collect::<rusqlite::Result<_>>()?;
    let said: BTreeSet<String> = listed.iter().map(|id| (*id).to_owned()).collect();
    Ok((said != held || listed.len() != held.len())
        .then(|| "name each of the note's files once, in the order you want them".to_owned()))
}

fn asset_reorder(ctx: &CommandCtx<'_, '_>) -> Result<serde_json::Value> {
    let id = ctx.required_str("id")?;
    let order: Vec<String> = ctx.input["order"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    for (place, asset) in order.iter().enumerate() {
        let asset_bytes = crate::id::parse_id_bytes(asset)?;
        let changed = ctx.connection().execute(
            "UPDATE note_asset SET position = ?2 WHERE id = ?1 AND position <> ?2",
            rusqlite::params![asset_bytes, place as f64 + 1.0],
        )?;
        if changed > 0 {
            clear_teaching_starter(ctx, id)?;
        }
    }
    Ok(serde_json::json!({ "id": id }))
}

// ---------------------------------------------------------------------------
// Import and export (#1173, item 14)
// ---------------------------------------------------------------------------

use crate::commands::note_portable::{self as portable, Entry, Parsed, SourceFile};

/// The note an import file belongs beside: its folder and its stem, folded.
type NoteKey = (Option<String>, String);

/// An asset file of an import: the hash of its bytes, its name and its media type.
type AssetFile = (String, String, String);

/// The most files one import takes.
const IMPORT_MAX_FILES: usize = 5_000;

/// The files, as an array or (how a screen's act carries a list) as JSON text of one. A file is
/// its text, or (an asset) the hash of bytes the shell has put in the content store.
fn source_files(ctx: &CommandCtx<'_, '_>) -> Vec<SourceFile> {
    let listed = match ctx.input.get("files") {
        Some(serde_json::Value::String(text)) => {
            serde_json::from_str::<Vec<serde_json::Value>>(text).unwrap_or_default()
        }
        Some(serde_json::Value::Array(items)) => items.clone(),
        _ => Vec::new(),
    };
    let text = |file: &serde_json::Value, key: &str| {
        file.get(key)
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
    };
    listed
        .iter()
        .take(IMPORT_MAX_FILES)
        .filter_map(|file| {
            let blob = text(file, "blob");
            let words = text(file, "text");
            (blob.is_some() || words.is_some()).then(|| SourceFile {
                path: text(file, "path").unwrap_or_default(),
                text: words.unwrap_or_default(),
                blob,
                media_type: text(file, "media_type"),
            })
        })
        .filter(|file| !file.path.is_empty())
        .collect()
}

/// The live notes among `wanted` titles that already hold these words, as `(title, body)` with the
/// title folded as SQLite's `lower` does (ASCII). ONE SCAN of the vault's notes per command, not
/// one per imported note (#1202): only a note whose title an imported one carries is kept, so what
/// is held is bounded by the import, not the vault.
fn normalize_import_key(path: &str) -> Option<String> {
    let key = path
        .trim()
        .replace('\\', "/")
        .split('/')
        .filter(|segment| !segment.is_empty() && *segment != ".")
        .collect::<Vec<_>>()
        .join("/");
    (!key.is_empty()).then_some(key)
}

fn notes_held(
    ctx: &CommandCtx<'_, '_>,
    wanted: &BTreeSet<String>,
) -> Result<HashSet<(String, String)>> {
    let mut held = HashSet::new();
    if wanted.is_empty() {
        return Ok(held);
    }
    let mut live = ctx.connection().prepare_cached(
        "SELECT lower(e.title), n.body FROM entity e JOIN note n ON n.id = e.id
          WHERE e.kind = ?1 AND e.deleted_at IS NULL",
    )?;
    let mut rows = live.query([Kind::Note.as_str()])?;
    while let Some(row) = rows.next()? {
        let title: String = row.get(0)?;
        if wanted.contains(&title) {
            held.insert((title, twin_body(&row.get::<_, String>(1)?)));
        }
    }
    Ok(held)
}

/// A body as two copies of one note are told alike: a picture's file has another name in each vault.
fn twin_body(body: &str) -> String {
    crate::rich_text::rename_pictures(body, |_| Some(String::new()))
}

/// How many of the `titles` name a live linkable item already in the vault, by the same query a
/// save resolves with.
fn named_titles(ctx: &CommandCtx<'_, '_>, titles: &[String]) -> Result<HashSet<String>> {
    let mut named = HashSet::new();
    let mut statement = ctx.connection().prepare_cached(NAMED_BY)?;
    for title in titles {
        if named.contains(&title.to_lowercase()) {
            continue;
        }
        if statement.exists(rusqlite::params![&[][..], title])? {
            named.insert(title.to_lowercase());
        }
    }
    Ok(named)
}

/// One nested notebook segment under `parent` (`None` at root), made when missing.
fn notebook_under(
    ctx: &CommandCtx<'_, '_>,
    parent: Option<&str>,
    title: &str,
) -> Result<(String, bool)> {
    let parent_bytes = crate::id::parse_opt_id_bytes(parent)?;
    let found: Option<String> = ctx
        .connection()
        .query_row(
            "SELECT id FROM entity WHERE kind = ?1 AND deleted_at IS NULL
                AND parent_id IS ?3
                AND title = ?2 COLLATE NOCASE ORDER BY created_at, id LIMIT 1",
            rusqlite::params![Kind::Notebook.as_str(), title, parent_bytes],
            |row| crate::id::get_id(row, 0),
        )
        .optional()?;
    if let Some(id) = found {
        return Ok((id, false));
    }
    let id = ctx.insert_entity_under(Kind::Notebook, title, parent)?;
    let id_bytes = crate::id::parse_id_bytes(&id)?;
    ctx.connection().execute(
        "INSERT INTO grouping (id, kind, position)
         VALUES (?1, ?2,
                 (SELECT COALESCE(MAX(c.position), 0) + 1 FROM grouping c
                    JOIN entity e ON e.id = c.id
                   WHERE c.kind = ?2 AND e.parent_id IS ?3))",
        rusqlite::params![id_bytes, Kind::Notebook.as_str(), parent_bytes],
    )?;
    Ok((id, true))
}

/// Resolve or create a nested notebook path (`["Work", "2026"]`), returning the leaf notebook id.
fn resolve_notebook_path(
    ctx: &CommandCtx<'_, '_>,
    segments: &[String],
    books: &mut BTreeMap<String, String>,
    created_books: &mut BTreeSet<String>,
) -> Result<Option<String>> {
    if segments.is_empty() {
        return Ok(None);
    }
    let mut parent: Option<String> = None;
    let mut prefix = String::new();
    for seg in segments {
        if !prefix.is_empty() {
            prefix.push('/');
        }
        prefix.push_str(&seg.to_lowercase());
        if let Some(existing) = books.get(&prefix) {
            parent = Some(existing.clone());
            continue;
        }
        let (id, created) = notebook_under(ctx, parent.as_deref(), seg)?;
        if created {
            created_books.insert(id.clone());
        }
        books.insert(prefix.clone(), id.clone());
        parent = Some(id);
    }
    Ok(parent)
}

/// Non-`.assets/` blob files carried in an import batch, indexed for vault-wide attachment lookup.
struct VaultAttachments {
    by_rel_path: BTreeMap<String, AssetFile>,
    by_name: BTreeMap<String, Vec<String>>,
}

fn collect_vault_attachments(
    ctx: &CommandCtx<'_, '_>,
    files: &[SourceFile],
) -> Result<VaultAttachments> {
    let mut by_rel_path = BTreeMap::new();
    let mut by_name: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for file in files {
        let Some(hash) = file.blob.as_deref() else {
            continue;
        };
        if portable::asset_owner(&file.path).is_some()
            || super::blob::bytes_refusal(ctx, hash)?.is_some()
        {
            continue;
        }
        let normalized = file.path.replace('\\', "/");
        let clean = normalized
            .split('/')
            .filter(|s| !s.is_empty() && *s != ".")
            .collect::<Vec<_>>()
            .join("/");
        if clean.is_empty() {
            continue;
        }
        let name = clean.rsplit('/').next().unwrap_or(&clean).to_owned();
        let media_type = file
            .media_type
            .clone()
            .filter(|kind| !kind.trim().is_empty())
            .unwrap_or_else(|| "application/octet-stream".to_owned());
        let key = clean.to_lowercase();
        let folded_name = name.to_lowercase();
        by_rel_path.insert(key.clone(), (hash.to_owned(), name, media_type));
        by_name.entry(folded_name).or_default().push(key);
    }
    Ok(VaultAttachments {
        by_rel_path,
        by_name,
    })
}

/// Find non-`.assets/` attachments referenced by a note's body (`![[file]]` or `[](path)`), each
/// with every way the body names it.
fn match_referenced_attachments(
    note: &Parsed,
    vault_assets: &VaultAttachments,
    used_relpaths: &mut HashSet<String>,
) -> Vec<(Vec<String>, AssetFile)> {
    let mut out: Vec<(Vec<String>, AssetFile)> = Vec::new();
    let mut seen_for_note: HashMap<String, usize> = HashMap::new();
    let note_folder = (!note.notebook_path.is_empty()).then(|| note.notebook_path.join("/"));
    for raw in portable::referenced_assets(&note.body) {
        let norm = raw
            .replace('\\', "/")
            .split('/')
            .filter(|s| !s.is_empty() && *s != ".")
            .collect::<Vec<_>>()
            .join("/");
        let mut candidates = Vec::new();
        if let Some(folder) = &note_folder {
            candidates.push(format!("{folder}/{norm}").to_lowercase());
        }
        candidates.push(norm.to_lowercase());
        let matched_key = candidates
            .into_iter()
            .find(|c| vault_assets.by_rel_path.contains_key(c))
            .or_else(|| {
                let base = norm.rsplit('/').next().unwrap_or(&norm).to_lowercase();
                vault_assets
                    .by_name
                    .get(&base)
                    .filter(|list| list.len() == 1)
                    .map(|list| list[0].clone())
            });
        let Some(key) = matched_key else { continue };
        if let Some(&at) = seen_for_note.get(&key) {
            out[at].0.push(raw);
        } else if let Some(asset) = vault_assets.by_rel_path.get(&key) {
            seen_for_note.insert(key.clone(), out.len());
            used_relpaths.insert(key);
            out.push((vec![raw], asset.clone()));
        }
    }
    out
}

/// The asset files an import carries, keyed by the note they sit beside, that the store holds.
fn assets_by_note(
    ctx: &CommandCtx<'_, '_>,
    files: &[SourceFile],
) -> Result<BTreeMap<NoteKey, Vec<AssetFile>>> {
    let mut by_note: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for file in files {
        let (Some(hash), Some(((folder, stem), name))) =
            (file.blob.as_deref(), portable::asset_owner(&file.path))
        else {
            continue;
        };
        if super::blob::bytes_refusal(ctx, hash)?.is_some() {
            continue;
        }
        let media_type = file
            .media_type
            .clone()
            .filter(|kind| !kind.trim().is_empty())
            .unwrap_or_else(|| "application/octet-stream".to_owned());
        by_note
            .entry((folder, stem))
            .or_default()
            .push((hash.to_owned(), name, media_type));
    }
    Ok(by_note)
}

/// `note.import`: read Markdown and text files as notes, with their `[[links]]`, `#tags`, journal
/// day and assets. With `dry_run` it writes nothing and answers what importing would do, for the
/// preview the member confirms. A note the vault already has (same title, same words) is skipped,
/// so importing twice adds nothing. It is a one-time arrival: each note is stamped with how it
/// came, and no origin or source is made.
fn import(ctx: &CommandCtx<'_, '_>) -> Result<serde_json::Value> {
    let dry_run = ctx
        .input
        .get("dry_run")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    let files = source_files(ctx);
    let total = files.len();
    // A file longer than a note may be is not imported, and is counted with the files that are not
    // notes: one big file never costs a folder its other notes.
    let mut assets = assets_by_note(ctx, &files)?;
    let vault_assets = collect_vault_attachments(ctx, &files)?;
    let mut seen: HashSet<(String, String)> = HashSet::new();
    let mut seen_keys: HashSet<String> = HashSet::new();
    let mut by_key_stmt = ctx.connection().prepare_cached(
        "SELECT EXISTS (SELECT 1 FROM note INDEXED BY note_by_import_key WHERE import_key = ?1)",
    )?;
    let mut skipped = 0_usize;
    // THE VAULT IS READ ONCE, and a file's twin is found by hash: the work is bounded by
    // construction.
    let parsed: Vec<(Parsed, Option<NoteKey>, Option<String>)> = files
        .iter()
        .filter(|file| file.text.len() <= BODY_BUDGET_BYTES)
        .filter_map(|file| {
            portable::parse(file).map(|note| {
                let import_key = normalize_import_key(&file.path);
                (note, portable::owner_key(&file.path), import_key)
            })
        })
        .collect();
    let held = notes_held(
        ctx,
        &parsed
            .iter()
            .map(|(note, _, _)| note.title.to_ascii_lowercase())
            .collect(),
    )?;
    let mut fresh: Vec<(Parsed, Option<NoteKey>, Option<String>)> = Vec::new();
    for (note, key, import_key) in parsed {
        let twin = (note.title.to_ascii_lowercase(), twin_body(&note.body));
        let known_key = match import_key.as_deref() {
            Some(k) => {
                by_key_stmt.query_row([k], |r| r.get::<_, bool>(0))?
                    || !seen_keys.insert(k.to_owned())
            }
            None => false,
        };
        if known_key || held.contains(&twin) || !seen.insert(twin) {
            skipped += 1;
        } else {
            fresh.push((note, key, import_key));
        }
    }
    let tags: BTreeSet<String> = fresh
        .iter()
        .flat_map(|(note, _, _)| note.tags.iter().map(|tag| tag.to_lowercase()))
        .collect();
    let mut notebooks: BTreeSet<String> = BTreeSet::new();
    for (note, _, _) in &fresh {
        let mut prefix = String::new();
        for seg in &note.notebook_path {
            if !prefix.is_empty() {
                prefix.push('/');
            }
            prefix.push_str(&seg.to_lowercase());
            notebooks.insert(prefix.clone());
        }
    }
    let imported_titles: BTreeSet<String> = fresh
        .iter()
        .map(|(note, _, _)| note.title.to_lowercase())
        .collect();
    let (mut links, mut unresolved) = (0_usize, 0_usize);
    let said: Vec<Vec<String>> = fresh
        .iter()
        .map(|(note, _, _)| wikilinks(&note.body))
        .collect();
    let named = named_titles(ctx, &said.iter().flatten().cloned().collect::<Vec<_>>())?;
    for title in said.iter().flatten() {
        if imported_titles.contains(&title.to_lowercase()) || named.contains(&title.to_lowercase())
        {
            links += 1;
        } else {
            unresolved += 1;
        }
    }
    let asset_keys: BTreeSet<NoteKey> =
        fresh.iter().filter_map(|(_, key, _)| key.clone()).collect();
    let sidecar_taken = asset_keys
        .iter()
        .filter_map(|key| assets.get(key))
        .map(Vec::len)
        .try_fold(0_usize, usize::checked_add)
        .ok_or_else(|| VaultError::Invariant {
            context: "note import asset count overflowed".to_owned(),
        })?;
    let mut used_vault_relpaths = HashSet::new();
    let mut extra_assets_by_note = Vec::with_capacity(fresh.len());
    for (note, _, _) in &fresh {
        extra_assets_by_note.push(match_referenced_attachments(
            note,
            &vault_assets,
            &mut used_vault_relpaths,
        ));
    }
    let taken = sidecar_taken
        .checked_add(used_vault_relpaths.len())
        .ok_or_else(|| VaultError::Invariant {
            context: "note import asset count overflowed".to_owned(),
        })?;
    let accounted = fresh
        .len()
        .checked_add(skipped)
        .and_then(|count| count.checked_add(taken))
        .ok_or_else(|| VaultError::Invariant {
            context: "note import file counts overflowed".to_owned(),
        })?;
    let ignored = total
        .checked_sub(accounted)
        .ok_or_else(|| VaultError::Invariant {
            context: "note import accounted for more files than were selected".to_owned(),
        })?;
    let mut report = serde_json::json!({
        "notes": fresh.len(),
        "skipped": skipped,
        "ignored": ignored,
        "tags": tags.len(),
        "notebooks": notebooks.len(),
        "assets": taken,
        "links": links,
        "unresolved": unresolved,
        "dry_run": dry_run,
        "created_ids": [],
        "created_items": [],
    });
    if dry_run {
        return Ok(report);
    }
    let mut books: BTreeMap<String, String> = BTreeMap::new();
    let mut created_books = BTreeSet::new();
    let mut made: Vec<String> = Vec::new();
    for ((note, key, import_key), extra_assets) in fresh.iter().zip(extra_assets_by_note) {
        let notebook =
            resolve_notebook_path(ctx, &note.notebook_path, &mut books, &mut created_books)?;
        // A day the file names that is not one is dropped, not refused: the words are what came.
        let day = note.journal_on.as_deref().filter(|day| {
            ctx.connection()
                .query_row("SELECT date(?1) IS ?1", [day], |row| row.get(0))
                .unwrap_or(false)
        });
        let mut attached: Vec<(Vec<String>, AssetFile)> = key
            .as_ref()
            .and_then(|key| Some((key, assets.remove(key)?)))
            .map(|((_, stem), files)| {
                let named = |file: AssetFile| {
                    let path = format!("{stem}{}/{}", portable::ASSETS_SUFFIX, file.1);
                    (vec![path], file)
                };
                files.into_iter().map(named).collect()
            })
            .unwrap_or_default();
        attached.extend(extra_assets);
        let attached: Vec<(String, Vec<String>, AssetFile)> = attached
            .into_iter()
            .map(|(paths, file)| (ctx.next_id(), paths, file))
            .collect();
        let body = crate::rich_text::rename_pictures(&note.body, |file| {
            let file = portable::read_address(file);
            let file = file
                .trim_start_matches("./")
                .trim_start_matches('/')
                .to_lowercase();
            attached
                .iter()
                .filter(|(_, _, (_, _, media_type))| media_type.starts_with("image/"))
                .find(|(_, paths, _)| paths.iter().any(|path| path.to_lowercase() == file))
                .map(|(id, _, _)| format!("{}{id}", crate::rich_text::ASSET))
        });
        let id = found(
            ctx,
            &Founding {
                title: &note.title,
                body: &body,
                parent_id: notebook.as_deref(),
                journal_on: day,
                mood: day.and(note.mood.as_deref().map(str::trim)),
                import_key: import_key.as_deref(),
                properties: note.properties.as_ref(),
                ..Founding::default()
            },
        )?;
        for tag in &note.tags {
            let concept = crate::commands::tag::ensure_tag(ctx, tag)?;
            set_tagged(ctx, &id, &concept, Tagging::ByHand)?;
        }
        for (asset, _, (hash, name, media_type)) in &attached {
            add_asset(ctx, &id, asset, (hash, name, media_type))?;
        }
        arrival::record(ctx, &id, Kind::Note)?;
        made.push(id);
    }
    // A link to a note imported after the one that names it resolved when that note was made
    // (`resolve_waiting`): nothing to do here.
    report["ids"] = serde_json::json!(made);
    let mut created_ids: Vec<String> = created_books.iter().cloned().collect();
    created_ids.extend(made.iter().cloned());
    report["created_ids"] = serde_json::json!(created_ids);
    report["created_items"] = serde_json::json!(
        created_ids
            .iter()
            .map(|id| serde_json::json!({ "id": id, "expected_rev": 0 }))
            .collect::<Vec<_>>()
    );
    Ok(report)
}

#[derive(serde::Deserialize)]
struct ExportNoteInput {
    notebook_id: Option<String>,
}

fn pre_export(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let Some(id) = ctx.optional_str("notebook_id") else {
        return Ok(None);
    };
    Ok(match lookup_live(ctx.connection(), id)? {
        Err(sentence) => Some(sentence),
        Ok(found) if found.kind != Kind::Notebook => {
            Some("Choose a notebook to export.".to_owned())
        }
        Ok(_) => None,
    })
}

/// `note.export`: the member's notes (a notebook's, or all) as Markdown files in an archive, a
/// folder per notebook, `[[links]]` as written, tags and the journal day in front matter, each
/// note's assets beside it. Writes nothing.
fn export(ctx: &CommandCtx<'_, '_>) -> Result<serde_json::Value> {
    let input: ExportNoteInput = ctx.parse_input()?;
    let mut archive = markdown_entries(ctx.connection(), input.notebook_id.as_deref())?;
    let count = archive.note_ids.len();
    let mut weight = 0_i64;
    let mut missing_assets = 0_usize;
    for asset in std::mem::take(&mut archive.assets) {
        weight += asset.size;
        if weight > EXPORT_ASSET_BYTES {
            return Err(VaultError::Refused {
                sentence:
                    "Those files are too large to export at once. Export one notebook at a time."
                        .to_owned(),
            });
        }
        match ctx.blobs().and_then(|store| store.get(&asset.hash).ok()) {
            Some(bytes) => archive.entries.push(Entry {
                path: asset.path,
                bytes,
            }),
            None => missing_assets += 1,
        }
    }
    let bytes = portable::zip(&archive.entries);
    Ok(serde_json::json!({
        "name": format!("{}.zip", archive.name),
        "media_type": "application/zip",
        "count": count,
        "missing_assets": missing_assets,
        "content": base64::Engine::encode(&base64::engine::general_purpose::STANDARD, bytes),
    }))
}

/// An image or file placed in a note: where the archive puts it, and which stored bytes it is.
/// Nothing is read here; `note.export` reads each, the whole-vault export streams each.
pub(crate) struct AssetRef {
    pub path: String,
    pub hash: String,
    pub size: i64,
}

/// The Markdown files of the member's notes, and the assets they link to.
pub(crate) struct Archive {
    pub name: String,
    /// The Markdown text only.
    pub entries: Vec<Entry>,
    pub note_ids: Vec<String>,
    /// Each asset, in note order, at the path its note's Markdown links to.
    pub assets: Vec<AssetRef>,
}

/// The archive's name and the Markdown files of the member's notes (a notebook's with the
/// notebooks in it, or all), a folder per notebook, each note's assets in `<stem>.assets/` beside
/// it. `note.export` zips them; the whole-vault export writes the same entries under `Notes/`.
pub(crate) fn markdown_entries(
    connection: &rusqlite::Connection,
    notebook: Option<&str>,
) -> Result<Archive> {
    let notebook_bytes = crate::id::parse_opt_id_bytes(notebook)?;
    let mut archive_name = "Notes".to_owned();
    if let Some(id_bytes) = notebook_bytes {
        let title: Option<String> = connection
            .query_row(
                "SELECT title FROM entity WHERE id = ?1",
                [id_bytes],
                |row| row.get(0),
            )
            .optional()?;
        archive_name = title.map_or_else(|| "Notes".to_owned(), |t| portable::file_stem(&t));
    }
    let mut nb_rows = connection.prepare_cached(
        "SELECT e.id, e.parent_id, e.title
           FROM grouping c JOIN entity e ON e.id = c.id
          WHERE c.kind = ?1 AND e.deleted_at IS NULL",
    )?;
    let nb_map: BTreeMap<Vec<u8>, (Option<Vec<u8>>, String)> = nb_rows
        .query_map([Kind::Notebook.as_str()], |row| {
            Ok((
                row.get::<_, Vec<u8>>(0)?,
                (row.get::<_, Option<Vec<u8>>>(1)?, row.get::<_, String>(2)?),
            ))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let mut statement = connection.prepare_cached(
        "WITH RECURSIVE scope(id) AS (
           SELECT id FROM entity WHERE id = ?2
           UNION
           SELECT e.id FROM entity e JOIN scope s ON e.parent_id = s.id
            WHERE e.kind = ?3 AND e.deleted_at IS NULL)
         SELECT e.id, e.title, n.body, n.journal_on, e.parent_id, n.mood, n.properties
           FROM entity e JOIN note n ON n.id = e.id
          WHERE e.kind = ?4 AND e.deleted_at IS NULL
            AND (?1 = 0 OR e.parent_id IN (SELECT id FROM scope))
          ORDER BY e.n",
    )?;
    let rows = statement
        .query_map(
            rusqlite::params![
                i64::from(notebook.is_some()),
                notebook_bytes,
                Kind::Notebook.as_str(),
                Kind::Note.as_str()
            ],
            |row| {
                Ok((
                    row.get::<_, Vec<u8>>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, Option<Vec<u8>>>(4)?,
                    row.get::<_, Option<String>>(5)?,
                    row.get::<_, Option<String>>(6)?,
                ))
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut tags = connection.prepare_cached(
        "SELECT c.key FROM edge t JOIN grouping c ON c.id = t.to_id AND c.kind = ?2
          WHERE t.from_id = ?1 AND t.rel = 'tagged' ORDER BY c.key",
    )?;
    let mut assets = connection.prepare_cached(
        "SELECT a.name, a.blob, b.size, a.id FROM note_asset a JOIN blob b ON b.hash = a.blob
          WHERE a.note_id = ?1 ORDER BY a.position, a.id",
    )?;
    let mut paths = ArchivePaths::default();
    let mut entries: Vec<Entry> = Vec::new();
    let mut refs: Vec<AssetRef> = Vec::new();
    let mut note_ids = Vec::with_capacity(rows.len());
    for (id_bytes, title, body, day, parent_id, mood, props_json) in rows {
        let labels = tags
            .query_map(
                rusqlite::params![id_bytes.as_slice(), Kind::Tag.as_str()],
                |row| row.get::<_, String>(0),
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut folder_segments = Vec::new();
        let mut cursor = parent_id;
        let mut guard = 0usize;
        while let Some(nb_id) = cursor
            && guard < 64
        {
            guard += 1;
            let Some((next_parent, nb_title)) = nb_map.get(&nb_id) else {
                break;
            };
            folder_segments.push((nb_id.clone(), portable::file_stem(nb_title)));
            if notebook_bytes.as_ref().map(<[u8; 16]>::as_slice) == Some(nb_id.as_slice()) {
                break;
            }
            cursor = next_parent.clone();
        }
        let mut folder = String::new();
        for (id, name) in folder_segments.into_iter().rev() {
            folder = paths.folder(&id, &folder, &name);
        }
        let props_val: Option<serde_json::Value> = props_json
            .as_deref()
            .and_then(|s| serde_json::from_str(s).ok());
        let stem = portable::file_stem(&title);
        let held = assets
            .query_map([id_bytes.as_slice()], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    crate::blob::encode_hash(&row.get::<_, Vec<u8>>(1)?),
                    row.get::<_, i64>(2)?,
                    crate::id::get_id(row, 3)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let requested = format!("{folder}{stem}.md");
        let stem_used = loop {
            let path = paths.file(&requested);
            let stem = &path[folder.len()..path.len() - ".md".len()];
            if held.is_empty()
                || paths.reserve(&format!("{folder}{stem}{}", portable::ASSETS_SUFFIX))
            {
                break stem.to_owned();
            }
        };
        note_ids.push(crate::id::format_id_bytes(&id_bytes)?);
        let mut names = ArchivePaths::default();
        let mut files: HashMap<String, String> = HashMap::new();
        for (name, hash, size, asset) in held {
            let file = names.attachment(&portable::file_name(&name));
            let beside = format!("{stem_used}{}/{file}", portable::ASSETS_SUFFIX);
            refs.push(AssetRef {
                path: format!("{folder}{beside}"),
                hash,
                size,
            });
            files.insert(asset, portable::written_address(&beside));
        }
        let body = crate::rich_text::rename_pictures(&body, |file| {
            files
                .get(file.strip_prefix(crate::rich_text::ASSET)?)
                .cloned()
        });
        entries.push(Entry {
            path: format!("{folder}{stem_used}.md"),
            bytes: portable::markdown_for_stem(
                &stem_used,
                &title,
                &body,
                &labels,
                day.as_deref(),
                mood.as_deref(),
                props_val.as_ref(),
            )
            .into_bytes(),
        });
    }
    Ok(Archive {
        name: archive_name,
        entries,
        note_ids,
        assets: refs,
    })
}

// ---------------------------------------------------------------------------
// The registry
// ---------------------------------------------------------------------------

#[must_use]
pub fn definitions() -> Vec<CommandDefinition> {
    const CREATE: &[CommandCondition] = &[CommandCondition {
        predicate: "note_has_a_title_a_body_within_budget_a_day_and_a_notebook",
        check: pre_create,
    }];
    const EDIT: &[CommandCondition] = &[
        STALE_GUARD[0],
        STALE_GUARD[1],
        CommandCondition {
            predicate: "note_is_live_and_titled_and_body_within_budget_and_a_day",
            check: pre_edit,
        },
    ];
    const ITEMS: &str = r#"{
        "type": "object",
        "required": ["id", "items"],
        "additionalProperties": false,
        "properties": {
            "id": {"type": "string", "minLength": 1},
            "items": {"type": "array", "minItems": 1, "maxItems": 512, "items": {"type": "string", "minLength": 1}},
            "expected_rev": {"type": "integer", "minimum": 0}
        }
    }"#;
    const RESTORE: &[CommandCondition] = &[CommandCondition {
        predicate: "note_is_live_and_version_is_its_own",
        check: pre_restore_version,
    }];
    const ASSET_ADD: &[CommandCondition] = &[
        STALE_GUARD[0],
        STALE_GUARD[1],
        CommandCondition {
            predicate: "note_is_live_and_file_is_named_and_its_bytes_are_held",
            check: pre_asset_add,
        },
    ];
    const ASSET_REMOVE: &[CommandCondition] = &[CommandCondition {
        predicate: "note_is_live_and_file_is_its_own",
        check: pre_asset_remove,
    }];
    const ASSET_REORDER: &[CommandCondition] = &[CommandCondition {
        predicate: "note_is_live_and_order_names_each_file_once",
        check: pre_asset_reorder,
    }];
    vec![
        CommandDefinition::plain(
            "note.import",
            "note",
            concat!(
                r#"{
              "type": "object",
              "required": ["files"],
              "additionalProperties": false,
              "properties": {
                "files": { "type": ["array", "string"] },
                "dry_run": { "type": "boolean" },
                "#,
                arrival::arrived_property!(),
                r#"
              }
            }"#
            ),
            Idempotency::Idempotent,
            &[],
            import,
        ),
        CommandDefinition::plain(
            "note.export",
            "note",
            r#"{
              "type": "object",
              "additionalProperties": false,
              "properties": {
                "notebook_id": { "type": ["string", "null"] }
              }
            }"#,
            Idempotency::Idempotent,
            &[CommandCondition {
                predicate: "note_export_names_a_live_notebook_if_scoped",
                check: pre_export,
            }],
            export,
        ),
        CommandDefinition::plain(
            "note.add",
            "note",
            concat!(
                r#"{
              "type": "object",
              "required": ["title"],
              "additionalProperties": false,
              "properties": {
                "id": { "type": "string", "minLength": 1 },
                "title": { "type": "string", "maxLength": 1000 },
                "body": { "type": "string" },
                "#,
                crate::commands::mention::pins_property!(),
                r#",
                "format": { "type": "string", "enum": "#,
                crate::lookups::vocab_json!(note_format),
                r#" },
                "parent_id": { "type": ["string", "null"] },
                "journal_on": { "type": ["string", "null"] },
                "mood": { "type": ["string", "null"], "maxLength": 100 },
                "properties": { "type": ["object", "null"] }
              }
            }"#
            ),
            Idempotency::Once,
            CREATE,
            create,
        ),
        CommandDefinition::plain(
            "note.edit",
            "note",
            concat!(
                r#"{
              "type": "object",
              "required": ["id"],
              "additionalProperties": false,
              "properties": {
                "id": { "type": "string", "minLength": 1 },
                "title": { "type": "string", "maxLength": 1000 },
                "body": { "type": "string" },
                "#,
                crate::commands::mention::pins_property!(),
                r#",
                "format": { "type": "string", "enum": "#,
                crate::lookups::vocab_json!(note_format),
                r#" },
                "journal_on": { "type": ["string", "null"] },
                "mood": { "type": ["string", "null"], "maxLength": 100 },
                "properties": { "type": ["object", "null"] },
                "expected_rev": { "type": "integer", "minimum": 0 }
              }
            }"#
            ),
            Idempotency::Idempotent,
            EDIT,
            edit,
        ),
        CommandDefinition::plain(
            "note.append",
            "note",
            ITEMS,
            Idempotency::Once,
            EDIT,
            update_items,
        ),
        CommandDefinition::plain(
            "note.remove_item",
            "note",
            ITEMS,
            Idempotency::Once,
            EDIT,
            update_items,
        ),
        CommandDefinition::plain(
            "note.toggle_item",
            "note",
            ITEMS,
            Idempotency::Once,
            EDIT,
            update_items,
        ),
        CommandDefinition::plain(
            "note.restore_version",
            "note",
            r#"{
              "type": "object",
              "required": ["id", "seq"],
              "additionalProperties": false,
              "properties": {
                "id": { "type": "string", "minLength": 1 },
                "seq": { "type": "integer", "minimum": 1 }
              }
            }"#,
            Idempotency::Idempotent,
            RESTORE,
            restore_version,
        ),
        CommandDefinition::plain(
            "note.asset_add",
            "note",
            r#"{
              "type": "object",
              "required": ["id", "blob", "name", "media_type"],
              "additionalProperties": false,
              "properties": {
                "id": { "type": "string", "minLength": 1 },
                "blob": { "type": "string", "minLength": 64, "maxLength": 64 },
                "name": { "type": "string", "maxLength": 255 },
                "media_type": { "type": "string", "maxLength": 255 },
                "expected_rev": { "type": "integer", "minimum": 0 }
              }
            }"#,
            Idempotency::Once,
            ASSET_ADD,
            asset_add,
        ),
        CommandDefinition::plain(
            "note.asset_remove",
            "note",
            r#"{
              "type": "object",
              "required": ["id", "asset_id"],
              "additionalProperties": false,
              "properties": {
                "id": { "type": "string", "minLength": 1 },
                "asset_id": { "type": "string", "minLength": 1 }
              }
            }"#,
            Idempotency::Idempotent,
            ASSET_REMOVE,
            asset_remove,
        ),
        CommandDefinition::plain(
            "note.asset_reorder",
            "note",
            r#"{
              "type": "object",
              "required": ["id", "order"],
              "additionalProperties": false,
              "properties": {
                "id": { "type": "string", "minLength": 1 },
                "order": { "type": "array", "items": { "type": "string" } }
              }
            }"#,
            Idempotency::Idempotent,
            ASSET_REORDER,
            asset_reorder,
        ),
    ]
}

#[cfg(test)]
mod item_tests {
    use super::{BODY_BUDGET_BYTES, ItemError, patched_body};

    #[test]
    fn item_edits_preserve_order_marks_and_unrelated_lines() {
        let body = "Heading\n  - [X] One\n* Two\nTwo\n";
        let items = ["one".to_owned(), "TWO".to_owned()];
        let toggled = patched_body(body, "note.toggle_item", &items).unwrap();
        assert_eq!(toggled, "Heading\n  - [ ] One\n- [x] Two\nTwo\n");
        assert_eq!(
            patched_body(body, "note.remove_item", &items).unwrap(),
            "Heading\nTwo\n"
        );
        let added = patched_body(body, "note.append", &["Z".into(), "A".into()]).unwrap();
        assert_eq!(added, format!("{body}- [ ] Z\n- [ ] A"));
    }

    #[test]
    fn item_edits_refuse_the_whole_request_on_any_invalid_item() {
        let body = "- [x] One";
        assert_eq!(
            patched_body(body, "note.append", &["Two".into(), "one".into()]),
            Err(ItemError::Duplicate("one".into()))
        );
        assert_eq!(
            patched_body(body, "note.remove_item", &["One".into(), "Two".into()]),
            Err(ItemError::Missing("Two".into()))
        );
        assert_eq!(
            patched_body(body, "note.append", &["x".repeat(BODY_BUDGET_BYTES)]),
            Err(ItemError::TooLong)
        );
        assert_eq!(
            patched_body(body, "note.toggle_item", &[]),
            Err(ItemError::Invalid)
        );
    }
}
