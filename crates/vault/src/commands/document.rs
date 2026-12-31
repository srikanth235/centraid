//! `document.*`: a file the member keeps — add one, write one, replace its bytes, restore an older
//! version. The files a phone's folder holds are followed through [`FILES`].
//!
//! A document is an entity of kind `document` over one blob: the bytes' hash and what they are
//! (`media_type`) are columns of its row. **A folder is a place** (C2): a document sits in exactly
//! one folder or at the top level, and that is its home, `entity.parent_id`, like every kind's. A
//! document is made in a folder (`folder_id` at add) and moved with the shared `entity.move`; a
//! folder sits in a folder the same way; trashing a folder takes everything in it to the trash
//! (`trashed_by`) and restoring it brings back exactly that, and a document restored out of a
//! trashed folder lands at the top level. A document that belongs in two places gets a tag. Two
//! sibling folders may repeat a name. Identity is the wrapper, not the bytes: two documents may
//! share one blob, and adding the same file twice is two documents over one set of bytes, which
//! the blob plane stores once.
//!
//! Everything else a member does to a document is a shared verb: the name (`entity.retitle`), the
//! trash, the purge and the emptied trash (`entity.*`), a star (`entity.star`), a label
//! (`tag.add`), a folder (`container.add` of kind `folder`), an attachment to anything
//! (`edge.add`), and the words extracted from the bytes (`derivative.write` of variant `text`).
//! What is here is what only a document has.
//!
//! ## A version is the bytes that were replaced
//!
//! Replacing a document's bytes changes `document.blob`; **the commit door keeps the bytes it had**
//! (a `revision` whose `revision_blob` row, slot `blob`, names them, B3), so a document's earlier
//! bytes live as long as the document does and a trashed document keeps them until its purge. A
//! collection in the same commit cannot take them (the version about to be written names them).
//! A restore writes the current bytes as a version and the chosen ones as current, and a replace
//! or a restore that lands on the bytes already there writes nothing.
//!
//! ## Text
//!
//! A document whose media type is `text/*` can be written in place: `document.add` and
//! `document.edit` put the words into the content store through the command's blob door, claim the
//! blob, and keep the words as the blob's `text` derivative, which is what the search index reads.
//! Editing uses the note body budget. A text file may be larger and still searchable. The phone
//! can supply extracted text for other formats with `derivative.write` or alongside the file.
//!
//! ## A followed folder
//!
//! A folder a phone picks is a followed store ([`FILES`], the `files` system): its files fill one
//! folder of the vault, a file changed on the phone is a new version of its document, a file the
//! member renamed or replaced keeps the member's word, and a file gone from a complete read goes
//! to the trash unless the member edited it.

use std::collections::BTreeMap;

use rusqlite::{Connection, OptionalExtension};
use serde_json::Value as Json;

use crate::commands::edge;
use crate::commands::entity::{self, STALE_GUARD, home_refusal, lookup_live, with_rev};
use crate::commands::follow::{Child, Gone, Match, OriginRow, SystemMap};
use crate::commands::note::BODY_BUDGET_BYTES;
use crate::commands::tag;
use crate::commands::{
    CommandCondition, CommandCtx, CommandDefinition, Idempotency, arrival, deserialize_patch,
};
use crate::error::{Result, VaultError};
use crate::model::{Kind, fold_label};

/// A sentence when the home the command names (`folder_id`, or `home` for a capture inside an item)
/// cannot hold a document: it is not there, it is in the trash, or it is not a folder or an item a
/// capture may be filed in.
pub(crate) fn folder_refusal(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    if ctx.optional_str("folder_id").is_some() && ctx.optional_str("home").is_some() {
        return Ok(Some(
            "a document is in a folder or inside an item, not both".to_owned(),
        ));
    }
    if let Some(folder_id) = ctx.optional_str("folder_id") {
        match lookup_live(ctx.connection(), folder_id)? {
            Ok(folder) if folder.kind != Kind::Folder => {
                return Ok(Some(format!(
                    "a document does not go inside a {} as a folder",
                    folder.kind.noun()
                )));
            }
            Err(sentence) => return Ok(Some(sentence)),
            _ => {}
        }
    }
    home_refusal(
        ctx.connection(),
        Kind::Document,
        None,
        ctx.optional_str("folder_id")
            .or_else(|| ctx.optional_str("home")),
    )
}

/// A sentence when the bytes `key` names cannot be claimed: they are not claimed yet and the
/// command did not say how large they are (`size_key`).
///
/// **A command claims the bytes it names** (R-1135-5-9): the stage door only claims what the
/// phone counted, and a row never points at bytes nobody claimed.
pub(crate) fn pre_claimable(
    ctx: &CommandCtx<'_, '_>,
    key: &str,
    size_key: &str,
) -> Result<Option<String>> {
    let Some(hash) = ctx.optional_str(key) else {
        return Ok(None);
    };
    let held: i64 = match crate::blob::decode_hash(hash) {
        Some(bytes) => ctx.connection().query_row(
            "SELECT COUNT(*) FROM blob WHERE hash = ?1",
            [bytes.as_slice()],
            |row| row.get(0),
        )?,
        None => 0,
    };
    if let Some(blobs) = ctx.blobs()
        && !blobs.has(hash)?
    {
        return Ok(Some(
            "those bytes are not in this device's content store".to_owned(),
        ));
    }
    let sized = ctx.input.get(size_key).is_some_and(|size| !size.is_null());
    Ok((held == 0 && !sized)
        .then(|| "those bytes have not been counted; say how large they are".to_owned()))
}

/// Claim the bytes `key` names at the size the phone counted (`size_key`); bytes already claimed
/// are left as they are, and their size must agree.
pub(crate) fn claim(ctx: &CommandCtx<'_, '_>, key: &str, size_key: &str) -> Result<()> {
    if let (Some(hash), Some(size)) = (
        ctx.optional_str(key),
        ctx.input.get(size_key).and_then(Json::as_i64),
    ) {
        crate::blob::stage(ctx.connection(), hash, size)?;
    }
    Ok(())
}

pub(crate) fn no_store(ctx: &CommandCtx<'_, '_>) -> Option<String> {
    ctx.blobs()
        .is_none()
        .then(|| "this vault has nowhere to keep a file's bytes".to_owned())
}

fn title_refusal(ctx: &CommandCtx<'_, '_>) -> Option<String> {
    ctx.optional_str("title")
        .is_some_and(|title| title.trim().is_empty())
        .then(|| "Enter a name for the document.".to_owned())
}

/// A live document: a trashed one is frozen, restore it first.
fn live_document(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    Ok(
        match lookup_live(ctx.connection(), ctx.required_str("id")?)? {
            Err(sentence) => Some(sentence),
            Ok(found) if found.kind != Kind::Document => Some(format!(
                "“{}” is a {}, not a document",
                found.title,
                found.kind.noun()
            )),
            Ok(_) => None,
        },
    )
}

fn words_refusal(ctx: &CommandCtx<'_, '_>) -> Option<String> {
    let words = ctx.optional_str("body_text")?;
    (words.len() > BODY_BUDGET_BYTES)
        .then(|| "That text is too long to write here. Add it as a file instead.".to_owned())
}

fn expires_on_refusal(ctx: &CommandCtx<'_, '_>) -> Option<String> {
    let raw = ctx.optional_str("expires_on")?;
    (!valid_iso_day(raw)).then(|| "an expiry date must be YYYY-MM-DD".to_owned())
}

fn valid_iso_day(text: &str) -> bool {
    let bytes = text.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return false;
    }
    let (Ok(y), Ok(m), Ok(d)) = (
        text[0..4].parse::<i32>(),
        text[5..7].parse::<u32>(),
        text[8..10].parse::<u32>(),
    ) else {
        return false;
    };
    if !(1..=12).contains(&m) || d == 0 {
        return false;
    }
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let max_d = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    d <= max_d
}

fn instant_ms(stated: &str) -> Result<i64> {
    crate::time::recurrence::parse_instant_ms(stated)
        .filter(|ms| *ms >= 0)
        .ok_or_else(|| VaultError::InvalidInput {
            name: "file_created_at".to_owned(),
            detail: "not a non-negative ISO-8601 UTC instant".to_owned(),
        })
}

#[derive(Clone, Copy)]
enum NewDocument {
    Text,
    File,
    Pdf,
}

impl NewDocument {
    fn from_input(input: &Json) -> Self {
        if input.get("blob").is_some() {
            Self::File
        } else if input.get("sources").is_some() {
            Self::Pdf
        } else {
            Self::Text
        }
    }
}

fn pre_add(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    match NewDocument::from_input(&ctx.input) {
        NewDocument::Text => pre_create_text(ctx),
        NewDocument::File
            if matches!(ctx.settling_as().actor, crate::history::Actor::Assistant) =>
        {
            Ok(Some("Choose a file in Docs.".to_owned()))
        }
        NewDocument::File => pre_file(ctx),
        NewDocument::Pdf => super::pdf::pre_create(ctx),
    }
}

fn add(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    match NewDocument::from_input(&ctx.input) {
        NewDocument::Text => create_text(ctx),
        NewDocument::File => add_file(ctx),
        NewDocument::Pdf => super::pdf::create(ctx),
    }
}

fn pre_file(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    if ctx.required_str("title")?.trim().is_empty() {
        return Ok(Some("Enter a name for the document.".to_owned()));
    }
    if let Some(expires_on) = expires_on_refusal(ctx) {
        return Ok(Some(expires_on));
    }
    if let Some(created_at) = ctx.optional_str("file_created_at")
        && crate::time::recurrence::parse_instant_ms(created_at).is_none_or(|ms| ms < 0)
    {
        return Ok(Some(
            "a file creation time must be a non-negative ISO-8601 UTC instant".to_owned(),
        ));
    }
    if let Some(sentence) = pre_claimable(ctx, "blob", "size")? {
        return Ok(Some(sentence));
    }
    if let Some(sentence) = edge::attach_refusal(ctx, Kind::Document)? {
        return Ok(Some(sentence));
    }
    folder_refusal(ctx)
}

fn pre_create_text(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    if ctx.required_str("title")?.trim().is_empty() {
        return Ok(Some("Enter a name for the document.".to_owned()));
    }
    if let Some(sentence) = no_store(ctx).or_else(|| words_refusal(ctx)) {
        return Ok(Some(sentence));
    }
    folder_refusal(ctx)
}

/// The media type of the document's current bytes.
pub(crate) fn media_type_of(ctx: &CommandCtx<'_, '_>, id: &str) -> Result<Option<String>> {
    let id_bytes = crate::id::parse_id_bytes(id)?;
    Ok(ctx
        .connection()
        .query_row(
            "SELECT media_type FROM document WHERE id = ?1",
            [id_bytes],
            |row| row.get(0),
        )
        .optional()?)
}

fn pre_edit(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    if let Some(sentence) = live_document(ctx)? {
        return Ok(Some(sentence));
    }
    let media_type = media_type_of(ctx, ctx.required_str("id")?)?.unwrap_or_default();
    if ctx.optional_str("body_text").is_some()
        && !crate::blob::base_media_type(&media_type).starts_with("text/")
    {
        return Ok(Some(format!(
            "this document is {media_type}; its words can only be written in place when it is \
             text — replace its bytes instead"
        )));
    }
    if ctx.optional_str("body_text").is_some()
        && let Some(sentence) = no_store(ctx).or_else(|| words_refusal(ctx))
    {
        return Ok(Some(sentence));
    }
    if let Some(sentence) = expires_on_refusal(ctx) {
        return Ok(Some(sentence));
    }
    Ok(title_refusal(ctx))
}

fn pre_replace(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    if let Some(sentence) = live_document(ctx)? {
        return Ok(Some(sentence));
    }
    if let Some(sentence) = expires_on_refusal(ctx) {
        return Ok(Some(sentence));
    }
    if let Some(sentence) = pre_claimable(ctx, "blob", "size")? {
        return Ok(Some(sentence));
    }
    Ok(title_refusal(ctx))
}

fn pre_restore_version(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    if let Some(sentence) = live_document(ctx)? {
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

/// Found a document over bytes already claimed: the entity in its folder and the kind row.
///
/// The one birth of a document, public so any command that files a document the same way reaches
/// one place.
pub fn found(
    ctx: &CommandCtx<'_, '_>,
    id: Option<&str>,
    title: &str,
    blob: &str,
    media_type: &str,
    folder: Option<&str>,
) -> Result<String> {
    found_with_meta(ctx, id, title, blob, media_type, folder, None, None, None)
}

#[allow(clippy::too_many_arguments)]
fn found_with_meta(
    ctx: &CommandCtx<'_, '_>,
    id: Option<&str>,
    title: &str,
    blob: &str,
    media_type: &str,
    folder: Option<&str>,
    original_name: Option<&str>,
    file_created_at: Option<i64>,
    expires_on: Option<&str>,
) -> Result<String> {
    let title = title.trim();
    let parent = folder;
    let id = match id {
        Some(id) => {
            ctx.insert_entity_in(id, Kind::Document, title, parent)?;
            id.to_owned()
        }
        None => ctx.insert_entity_under(Kind::Document, title, parent)?,
    };
    let id_bytes = crate::id::parse_id_bytes(&id)?;
    let blob_bytes = crate::blob::require_hash("blob", blob)?;
    let original_name = original_name.map(str::trim).filter(|s| !s.is_empty());
    ctx.connection().execute(
        "INSERT INTO document (id, blob, media_type, original_name, file_created_at, expires_on)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        rusqlite::params![
            id_bytes,
            blob_bytes.as_slice(),
            media_type,
            original_name,
            file_created_at,
            expires_on,
        ],
    )?;
    Ok(id)
}

/// Make `blob` the document's bytes. The ones it had are kept as a version by the commit door
/// ([`crate::history`]). Returns whether anything changed.
fn set_content(ctx: &CommandCtx<'_, '_>, id: &str, blob: &str, media_type: &str) -> Result<bool> {
    let id_bytes = crate::id::parse_id_bytes(id)?;
    let blob_bytes = crate::blob::require_hash("blob", blob)?;
    let changed = ctx.connection().execute(
        "UPDATE document SET blob = ?2, media_type = ?3
          WHERE id = ?1 AND (blob <> ?2 OR media_type <> ?3)",
        rusqlite::params![id_bytes, blob_bytes.as_slice(), media_type],
    )?;
    Ok(changed > 0)
}

/// Write words into the content store, claim them, and keep them as the text the search index
/// reads. Returns the blob's hash.
pub(crate) fn write_words(ctx: &CommandCtx<'_, '_>, words: &str) -> Result<String> {
    let store = ctx.blobs().ok_or_else(|| VaultError::Invariant {
        context: "a precondition said the vault had a content store".to_owned(),
    })?;
    let hash = store.put(words.as_bytes())?;
    crate::blob::stage(
        ctx.connection(),
        &hash,
        i64::try_from(words.len()).unwrap_or(i64::MAX),
    )?;
    crate::blob::write_derivative(ctx.connection(), &ctx.now, &hash, "text", None, Some(words))?;
    Ok(hash)
}

/// Bound automatic extraction independently of the smaller in-place editing budget.
const IMPORT_TEXT_BYTES: usize = 1024 * 1024;

/// Keep supplied text (for example OCR) or read a local UTF-8 text file on first import and
/// replacement. The text derivative feeds both document search and the inline viewer.
fn sync_extracted_text(
    ctx: &CommandCtx<'_, '_>,
    blob: &str,
    media_type: &str,
    text: Option<&str>,
) -> Result<()> {
    match text {
        Some("") => {
            let blob_bytes = crate::blob::require_hash("blob", blob)?;
            ctx.connection().execute(
                "DELETE FROM derivative WHERE blob = ?1 AND variant = 'text'",
                [blob_bytes.as_slice()],
            )?;
        }
        Some(words) => {
            crate::blob::write_derivative(
                ctx.connection(),
                &ctx.now,
                blob,
                "text",
                None,
                Some(words),
            )?;
        }
        None => {
            if crate::blob::base_media_type(media_type).starts_with("text/")
                && let Some(store) = ctx.blobs()
                && store
                    .size(blob)
                    .is_ok_and(|size| size <= IMPORT_TEXT_BYTES as u64)
                && let Ok(bytes) = store.get(blob)
                && bytes.len() <= IMPORT_TEXT_BYTES
                && !bytes.contains(&0)
                && let Ok(words) = std::str::from_utf8(&bytes)
            {
                let blob_bytes = crate::blob::require_hash("blob", blob)?;
                let has_text: bool = ctx.connection().query_row(
                    "SELECT EXISTS (SELECT 1 FROM derivative WHERE blob = ?1 AND variant = 'text')",
                    [blob_bytes.as_slice()],
                    |row| row.get(0),
                )?;
                if !has_text {
                    crate::blob::write_derivative(
                        ctx.connection(),
                        &ctx.now,
                        blob,
                        "text",
                        None,
                        Some(words),
                    )?;
                }
            }
        }
    }
    Ok(())
}

#[derive(serde::Deserialize)]
struct AddDocumentInput {
    id: Option<String>,
    title: String,
    blob: String,
    media_type: String,
    folder_id: Option<String>,
    home: Option<String>,
    attach_to: Option<String>,
    extracted_text: Option<String>,
    original_name: Option<String>,
    file_created_at: Option<String>,
    expires_on: Option<String>,
}

fn add_file(ctx: &CommandCtx<'_, '_>) -> Result<serde_json::Value> {
    let input: AddDocumentInput = ctx.parse_input()?;
    claim(ctx, "blob", "size")?;
    let media_type = crate::blob::resolve_media_type(ctx.blobs(), &input.blob, &input.media_type);
    sync_extracted_text(
        ctx,
        &input.blob,
        &media_type,
        input.extracted_text.as_deref(),
    )?;
    let original_name = input.original_name.as_deref();
    let file_created_at = input
        .file_created_at
        .as_deref()
        .map(instant_ms)
        .transpose()?;
    let id = found_with_meta(
        ctx,
        input.id.as_deref(),
        &input.title,
        &input.blob,
        &media_type,
        input.home.as_deref().or(input.folder_id.as_deref()),
        original_name,
        file_created_at,
        input.expires_on.as_deref(),
    )?;
    arrival::record(ctx, &id, Kind::Document)?;
    edge::attach(ctx, input.attach_to.as_deref(), &id)?;
    Ok(serde_json::json!({ "id": id }))
}

#[derive(serde::Deserialize)]
struct CreateTextInput {
    id: Option<String>,
    title: String,
    body_text: Option<String>,
    media_type: Option<String>,
    folder_id: Option<String>,
}

fn create_text(ctx: &CommandCtx<'_, '_>) -> Result<serde_json::Value> {
    let input: CreateTextInput = ctx.parse_input()?;
    let hash = write_words(ctx, input.body_text.as_deref().unwrap_or_default())?;
    let id = found(
        ctx,
        input.id.as_deref(),
        &input.title,
        &hash,
        input.media_type.as_deref().unwrap_or("text/plain"),
        input.folder_id.as_deref(),
    )?;
    crate::commands::mention::stage_item_pins(ctx, &id, Kind::Document)?;
    Ok(serde_json::json!({ "id": id }))
}

#[derive(serde::Deserialize)]
struct EditDocumentInput {
    id: String,
    body_text: Option<String>,
    title: Option<String>,
    #[serde(default, deserialize_with = "deserialize_patch")]
    expires_on: Option<Option<String>>,
}

/// A text document's words written anew, keeping its media type. Whether they changed.
pub(crate) fn set_text(ctx: &CommandCtx<'_, '_>, id: &str, words: &str) -> Result<bool> {
    let hash = write_words(ctx, words)?;
    let media_type = media_type_of(ctx, id)?.unwrap_or_default();
    set_content(ctx, id, &hash, &media_type)
}

fn edit(ctx: &CommandCtx<'_, '_>) -> Result<serde_json::Value> {
    let input: EditDocumentInput = ctx.parse_input()?;
    let mut changed = false;
    if let Some(words) = input.body_text.as_deref() {
        changed |= set_text(ctx, &input.id, words)?;
    }
    crate::commands::mention::stage_item_pins(ctx, &input.id, Kind::Document)?;
    if let Some(title) = input.title.as_deref() {
        changed |= entity::rename(ctx, &input.id, title.trim())?;
    }
    if let Some(expires_on) = input.expires_on {
        let id_bytes = crate::id::parse_id_bytes(&input.id)?;
        let updated = ctx.connection().execute(
            "UPDATE document SET expires_on = ?2 WHERE id = ?1 AND expires_on IS NOT ?2",
            rusqlite::params![id_bytes, expires_on],
        )?;
        changed |= updated > 0;
    }
    with_rev(
        ctx,
        &input.id,
        serde_json::json!({ "id": input.id, "changed": changed }),
    )
}

#[derive(serde::Deserialize)]
struct ReplaceDocumentInput {
    id: String,
    blob: String,
    media_type: Option<String>,
    title: Option<String>,
    extracted_text: Option<String>,
    expires_on: Option<String>,
}

fn replace(ctx: &CommandCtx<'_, '_>) -> Result<serde_json::Value> {
    let input: ReplaceDocumentInput = ctx.parse_input()?;
    let declared = match input.media_type {
        Some(media_type) => media_type,
        None => media_type_of(ctx, &input.id)?.unwrap_or_default(),
    };
    claim(ctx, "blob", "size")?;
    let media_type = crate::blob::resolve_media_type(ctx.blobs(), &input.blob, &declared);
    sync_extracted_text(
        ctx,
        &input.blob,
        &media_type,
        input.extracted_text.as_deref(),
    )?;
    let mut replaced = set_content(ctx, &input.id, &input.blob, &media_type)?;
    if let Some(expires_on) = input.expires_on.as_deref() {
        let id_bytes = crate::id::parse_id_bytes(&input.id)?;
        replaced |= ctx.connection().execute(
            "UPDATE document SET expires_on = ?2 WHERE id = ?1 AND expires_on IS NOT ?2",
            rusqlite::params![id_bytes, expires_on],
        )? > 0;
    }
    if let Some(title) = input.title.as_deref() {
        entity::rename(ctx, &input.id, title.trim())?;
    }
    Ok(serde_json::json!({ "id": input.id, "replaced": replaced }))
}

#[derive(serde::Deserialize)]
struct RestoreDocumentVersionInput {
    id: String,
    seq: Option<i64>,
}

fn restore_version(ctx: &CommandCtx<'_, '_>) -> Result<serde_json::Value> {
    let input: RestoreDocumentVersionInput = ctx.parse_input()?;
    // The bytes of the version: one path with every other restore (`history.restore_version`),
    // limited to the content, as this verb always was.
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
// The phone's files, followed
// ---------------------------------------------------------------------------

/// What a source last said of a record beyond what the model keeps, read back from
/// `source.stated`: the member cannot edit it, so the row always agrees with it, and a changed
/// statement is recorded by the engine and written nowhere else.
fn stated_read(connection: &Connection, id: &str) -> Result<Json> {
    let id_bytes = crate::id::parse_id_bytes(id)?;
    let stated: Option<String> = connection
        .query_row(
            "SELECT s.stated FROM source s JOIN origin o ON o.id = s.origin_id
              WHERE s.entity_id = ?1 AND o.retired_at IS NULL
              ORDER BY s.seen_at DESC, s.id LIMIT 1",
            [id_bytes],
            |row| row.get(0),
        )
        .optional()?;
    Ok(stated
        .and_then(|text| serde_json::from_str::<Json>(&text).ok())
        .and_then(|stated| stated.get("stat").cloned())
        .unwrap_or(Json::Null))
}

fn stated_canon(value: &Json) -> Json {
    value.clone()
}

fn stated_merge(_: &CommandCtx<'_, '_>, _: &str, _: Option<&Json>, _: &Json) -> Result<bool> {
    Ok(false)
}

fn stated_take(_: &CommandCtx<'_, '_>, _: &str, _: Option<&str>, _: &Json) -> Result<bool> {
    Ok(false)
}

/// A file's size and modification time as the phone last stated them.
///
/// The phone's cheap pre-check rides in the statement: a rescan of an unchanged folder reads no
/// bytes, because the phone asks the vault what each file last stated (`source.stated`) and
/// stages a file only when its size or time moved.
const STAT: Child = Child {
    name: "stat",
    read: |connection, id| stated_read(connection, id),
    canon: stated_canon,
    merge: stated_merge,
    items: None,
    take: stated_take,
    stamp: None,
};

fn files_origin_fills_for_entity(connection: &Connection, id: &str) -> Result<Option<String>> {
    let id_bytes = crate::id::parse_id_bytes(id)?;
    Ok(connection
        .query_row(
            "SELECT o.fills
               FROM source s
               JOIN origin o ON o.id = s.origin_id
              WHERE s.entity_id = ?1 AND o.system = 'files' AND o.retired_at IS NULL
              ORDER BY s.seen_at DESC, s.id LIMIT 1",
            [id_bytes],
            |row| crate::id::get_opt_id(row, 0),
        )
        .optional()?
        .flatten())
}

fn files_origin_fills(ctx: &CommandCtx<'_, '_>, id: &str) -> Result<Option<String>> {
    if let Some(fills) = files_origin_fills_for_entity(ctx.connection(), id)? {
        return Ok(Some(fills));
    }
    let Some(origin) = ctx.input.get("origin") else {
        return Ok(None);
    };
    if let Some(reference) = origin.get("ref").and_then(Json::as_str)
        && let Some(fills) = ctx
            .connection()
            .query_row(
                "SELECT fills FROM origin WHERE system = 'files' AND ref = ?1 AND retired_at IS NULL",
                [reference],
                |row| crate::id::get_opt_id(row, 0),
            )
            .optional()?
            .flatten()
    {
        return Ok(Some(fills));
    }
    if let Some(fills) = origin.get("fills").and_then(Json::as_str)
        && let Some(fills_bytes) = crate::id::try_parse_id_bytes(fills)
    {
        return Ok(ctx
            .connection()
            .query_row(
                "SELECT fills FROM origin WHERE system = 'files' AND fills = ?1 AND retired_at IS NULL",
                [fills_bytes.as_slice()],
                |row| crate::id::get_opt_id(row, 0),
            )
            .optional()?
            .flatten());
    }
    Ok(None)
}

fn folder_path_read_under(connection: &Connection, id: &str, fills_id: &str) -> Result<Json> {
    let mut segments = Vec::new();
    let mut cursor = id.to_owned();
    for _ in 0..256 {
        let cur_bytes = crate::id::parse_id_bytes(&cursor)?;
        let parent: Option<String> = connection
            .query_row(
                "SELECT parent_id FROM entity WHERE id = ?1",
                [cur_bytes],
                |row| crate::id::get_opt_id(row, 0),
            )
            .optional()?
            .flatten();
        let Some(parent_id) = parent else {
            return Ok(Json::Null);
        };
        if parent_id == fills_id {
            segments.reverse();
            return Ok(Json::String(segments.join("/")));
        }
        let parent_bytes = crate::id::parse_id_bytes(&parent_id)?;
        let row: Option<(String, String)> = connection
            .query_row(
                "SELECT title, kind FROM entity WHERE id = ?1",
                [parent_bytes],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let Some((title, kind)) = row else {
            return Ok(Json::Null);
        };
        if kind != Kind::Folder.as_str() {
            return Ok(Json::Null);
        }
        segments.push(title);
        cursor = parent_id;
    }
    Ok(Json::Null)
}

fn folder_path_read(connection: &Connection, id: &str) -> Result<Json> {
    let Some(fills_id) = files_origin_fills_for_entity(connection, id)? else {
        return Ok(Json::Null);
    };
    folder_path_read_under(connection, id, &fills_id)
}

fn folder_path_canon(value: &Json) -> Json {
    match value {
        Json::String(text) => Json::String(
            text.split('/')
                .map(str::trim)
                .filter(|segment| !segment.is_empty())
                .collect::<Vec<_>>()
                .join("/"),
        ),
        _ => Json::Null,
    }
}

fn ensure_folder_path(ctx: &CommandCtx<'_, '_>, root: &str, path: &str) -> Result<String> {
    let mut current = root.to_owned();
    for segment in path
        .split('/')
        .map(str::trim)
        .filter(|segment| !segment.is_empty())
    {
        let current_bytes = crate::id::parse_id_bytes(&current)?;
        if let Some(existing) = ctx
            .connection()
            .query_row(
                "SELECT c.id
                   FROM grouping c JOIN entity e ON e.id = c.id
                  WHERE c.kind = 'folder' AND e.parent_id IS ?1
                    AND e.title = ?2 COLLATE NOCASE AND e.deleted_at IS NULL
                  ORDER BY e.created_at, e.id LIMIT 1",
                rusqlite::params![current_bytes.as_slice(), segment],
                |row| crate::id::get_id(row, 0),
            )
            .optional()?
        {
            current = existing;
            continue;
        }
        let folder_id = ctx.insert_entity_under(Kind::Folder, segment, Some(&current))?;
        let folder_bytes = crate::id::parse_id_bytes(&folder_id)?;
        ctx.connection().execute(
            "INSERT INTO grouping (id, kind, position)
             VALUES (?1, 'folder',
               (SELECT COALESCE(MAX(c.position), 0) + 1 FROM grouping c JOIN entity e ON e.id = c.id
                 WHERE c.kind = 'folder' AND e.parent_id IS ?2))",
            rusqlite::params![folder_bytes, current_bytes],
        )?;
        current = folder_id;
    }
    Ok(current)
}

fn folder_path_merge(
    ctx: &CommandCtx<'_, '_>,
    id: &str,
    before: Option<&Json>,
    now: &Json,
) -> Result<bool> {
    let Some(fills_id) = files_origin_fills(ctx, id)? else {
        return Ok(false);
    };
    let wanted = folder_path_canon(now);
    let Some(wanted_path) = wanted.as_str() else {
        return Ok(false);
    };
    let held = folder_path_read_under(ctx.connection(), id, &fills_id)?;
    if held == wanted {
        return Ok(false);
    }
    let ours = match before {
        Some(said) => folder_path_canon(said) == held,
        None => held.as_str() == Some(""),
    };
    if !ours {
        return Ok(false);
    }
    let target = ensure_folder_path(ctx, &fills_id, wanted_path)?;
    entity::move_home(ctx, id, Some(&target))
}

fn folder_path_take(
    ctx: &CommandCtx<'_, '_>,
    id: &str,
    _item: Option<&str>,
    stated: &Json,
) -> Result<bool> {
    let Some(fills_id) = files_origin_fills(ctx, id)? else {
        return Ok(false);
    };
    let wanted = folder_path_canon(stated);
    let Some(wanted_path) = wanted.as_str() else {
        return Ok(false);
    };
    let target = ensure_folder_path(ctx, &fills_id, wanted_path)?;
    entity::move_home(ctx, id, Some(&target))
}

const FOLDER_PATH: Child = Child {
    name: "folder_path",
    read: folder_path_read,
    canon: folder_path_canon,
    merge: folder_path_merge,
    items: None,
    take: folder_path_take,
    stamp: None,
};

fn tags_read(connection: &Connection, id: &str) -> Result<Json> {
    let id_bytes = crate::id::parse_id_bytes(id)?;
    let mut statement = connection.prepare_cached(
        "SELECT e.title
           FROM edge x
           JOIN grouping c ON c.id = x.to_id
           JOIN entity e ON e.id = c.id
          WHERE x.from_id = ?1 AND x.rel = 'tagged'
            AND c.kind = 'tag' AND e.deleted_at IS NULL
          ORDER BY c.key, e.id",
    )?;
    let labels: Vec<Json> = statement
        .query_map([id_bytes], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?
        .into_iter()
        .map(Json::String)
        .collect();
    Ok(Json::Array(labels))
}

fn tags_keyed(value: &Json) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for entry in value.as_array().into_iter().flatten() {
        let Some(raw) = entry.as_str() else {
            continue;
        };
        let key = fold_label(raw);
        if key.is_empty() {
            continue;
        }
        let display = raw.split_whitespace().collect::<Vec<_>>().join(" ");
        out.entry(key).or_insert(display);
    }
    out
}

fn tags_canon(value: &Json) -> Json {
    Json::Array(tags_keyed(value).into_keys().map(Json::String).collect())
}

fn tags_items(value: &Json) -> BTreeMap<String, Json> {
    tags_keyed(value)
        .into_keys()
        .map(|key| (key.clone(), Json::String(key)))
        .collect()
}

fn set_tag(ctx: &CommandCtx<'_, '_>, id: &str, label: &str, on: bool) -> Result<bool> {
    if on {
        let tag_id = tag::ensure_tag(ctx, label)?;
        tag::set_tagged(ctx, id, &tag_id, tag::Tagging::ByHand)
    } else {
        match tag::find_concept(ctx.connection(), Kind::Tag, label)? {
            Some(tag_id) => tag::set_tagged(ctx, id, &tag_id, tag::Tagging::Off),
            None => Ok(false),
        }
    }
}

fn tags_merge(
    ctx: &CommandCtx<'_, '_>,
    id: &str,
    before: Option<&Json>,
    now: &Json,
) -> Result<bool> {
    let was = before.map(tags_keyed).unwrap_or_default();
    let wanted = tags_keyed(now);
    let held = tags_keyed(&tags_read(ctx.connection(), id)?);
    let keys: std::collections::BTreeSet<&String> =
        was.keys().chain(wanted.keys()).chain(held.keys()).collect();
    let mut changed = false;
    for key in keys {
        let (in_held, in_said, in_wants) = (
            held.contains_key(key),
            was.contains_key(key),
            wanted.contains_key(key),
        );
        if in_held != in_said || in_held == in_wants {
            continue;
        }
        changed |= if in_wants {
            set_tag(ctx, id, &wanted[key], true)?
        } else {
            set_tag(ctx, id, &held[key], false)?
        };
    }
    Ok(changed)
}

fn tags_take(
    ctx: &CommandCtx<'_, '_>,
    id: &str,
    item: Option<&str>,
    stated: &Json,
) -> Result<bool> {
    let said = tags_keyed(stated);
    let held = tags_keyed(&tags_read(ctx.connection(), id)?);
    let filter_key = item.map(fold_label);
    let keys: std::collections::BTreeSet<&String> = said.keys().chain(held.keys()).collect();
    let mut changed = false;
    for key in keys {
        if filter_key.as_ref().is_some_and(|wanted| wanted != key) {
            continue;
        }
        let (in_held, in_wants) = (held.contains_key(key), said.contains_key(key));
        if in_held == in_wants {
            continue;
        }
        changed |= if in_wants {
            set_tag(ctx, id, &said[key], true)?
        } else {
            set_tag(ctx, id, &held[key], false)?
        };
    }
    Ok(changed)
}

const TAGS: Child = Child {
    name: "tags",
    read: tags_read,
    canon: tags_canon,
    merge: tags_merge,
    items: Some(tags_items),
    take: tags_take,
    stamp: None,
};

/// What a file nobody said the type of is.
const UNKNOWN_TYPE: &str = "application/octet-stream";

fn file_defaults(
    _: &Connection,
    _: &OriginRow,
) -> Result<Vec<(&'static str, rusqlite::types::Value)>> {
    Ok(vec![(
        "media_type",
        rusqlite::types::Value::Text(UNKNOWN_TYPE.to_owned()),
    )])
}

fn file_shape(
    ctx: &CommandCtx<'_, '_>,
    fields: &mut serde_json::Map<String, Json>,
) -> std::result::Result<(), String> {
    if let Some(blob) = fields.get("blob").and_then(Json::as_str).map(str::to_owned) {
        let declared = fields
            .get("media_type")
            .and_then(Json::as_str)
            .unwrap_or(UNKNOWN_TYPE);
        let sniffed = crate::blob::resolve_media_type(ctx.blobs(), &blob, declared);
        fields.insert("media_type".to_owned(), Json::String(sniffed));
    }
    if !fields.contains_key("original_name")
        && let Some(title) = fields.get("title").and_then(Json::as_str).map(str::trim)
        && !title.is_empty()
    {
        fields.insert("original_name".to_owned(), Json::String(title.to_owned()));
    }
    crate::commands::follow::canonical_instants(fields, &["file_created_at"]);
    if let Some(value) = fields.get("file_created_at")
        && !value.is_null()
        && value
            .as_str()
            .and_then(crate::time::recurrence::parse_instant_ms)
            .is_none_or(|ms| ms < 0)
    {
        return Err("a file creation time must be a non-negative ISO-8601 UTC instant".to_owned());
    }
    Ok(())
}

fn settle_file(ctx: &CommandCtx<'_, '_>, id: &str) -> Result<()> {
    let id_bytes = crate::id::parse_id_bytes(id)?;
    let row: Option<(Vec<u8>, String)> = ctx
        .connection()
        .query_row(
            "SELECT blob, media_type FROM document WHERE id = ?1",
            [id_bytes.as_slice()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    if let Some((hash_bytes, media_type)) = row
        && let Ok(arr) = <[u8; 32]>::try_from(hash_bytes.as_slice())
    {
        let blob = crate::blob::encode_hash(&arr);
        sync_extracted_text(ctx, &blob, &media_type, None)?;
    }
    Ok(())
}

/// The `files` system: a document of the folder a phone's picked folder fills, over the bytes the
/// phone staged. A file is found again by its name; a file the phone no longer holds goes to the
/// trash unless the member edited it.
pub const FILES: SystemMap = SystemMap {
    system: "files",
    command: "follow.files",
    kind: Kind::Document,
    claims: Some("blob"),
    fields: &["blob", "media_type", "original_name", "file_created_at"],
    fixed: &[],
    children: &[STAT, FOLDER_PATH, TAGS],
    match_on: &[Match::Title],
    gone: Gone::Trash,
    window: None,
    defaults: file_defaults,
    founds: None,
    shape: file_shape,
    settle: settle_file,
    added: None,
};

#[must_use]
pub fn definitions() -> Vec<CommandDefinition> {
    const ADD: &[CommandCondition] = &[CommandCondition {
        predicate: "document_has_a_valid_source_and_folder",
        check: pre_add,
    }];
    const EDIT: &[CommandCondition] = &[
        STALE_GUARD[0],
        STALE_GUARD[1],
        CommandCondition {
            predicate: "document_is_live_text_and_words_within_budget",
            check: pre_edit,
        },
    ];
    const REPLACE: &[CommandCondition] = &[CommandCondition {
        predicate: "document_is_live_and_bytes_arrived",
        check: pre_replace,
    }];
    const RESTORE: &[CommandCondition] = &[CommandCondition {
        predicate: "document_is_live_and_version_is_its_own",
        check: pre_restore_version,
    }];
    vec![
        CommandDefinition::plain(
            "document.add",
            "document",
            concat!(
                r#"{
              "type": "object",
              "required": ["title"],
              "additionalProperties": false,
              "oneOf": [
                {
                  "title":"document.add",
                  "propertyNames":{"enum":["id","title","folder_id","body_text","media_type","mentions"]},
                  "properties":{"media_type":{"enum":["text/plain","text/markdown"]}}
                },
                {
                  "title":"document.add/file",
                  "required":["blob","media_type"],
                  "propertyNames":{"enum":["id","title","folder_id","blob","media_type","size","home",
                    "attach_to","extracted_text","original_name","file_created_at","expires_on","arrived_via","arrived_label"]}
                },
                {
                  "title":"document.add/pdf",
                  "required":["id","sources"],
                  "propertyNames":{"enum":["id","title","folder_id","sources"]}
                }
              ],
              "properties": {
                "id": { "type": "string", "minLength": 1 },
                "title": { "type": "string", "maxLength": 1000 },
                "body_text": { "type": "string" },
                "sources":{"type":"array","minItems":1,"maxItems":32,"items":{"type":"object",
                "required":["id","expected_rev"],"additionalProperties":false,"properties":{
                  "id":{"type":"string","minLength":1},"expected_rev":{"type":"integer","minimum":0},
                  "pages":{"type":["array","null"],"minItems":1,"maxItems":512,"items":{"type":"integer","minimum":1}}
                }}},
                "#,
                crate::commands::mention::pins_property!(),
                r#",
                "blob": { "type": "string", "minLength": 64, "maxLength": 64 },
                "media_type": { "type": "string", "minLength": 1 },
                "size": { "type": "integer", "minimum": 0 },
                "folder_id": { "type": ["string", "null"] },
                "home": { "type": ["string", "null"],
                  "description": "The item a capture is filed inside (a payment, an event, a workout, a note, a task, a person): it stays out of the top level and goes with the item." },
                "attach_to": { "type": ["string", "null"],
                  "description": "The item it is attached to while it stays in Docs." },
                "extracted_text": { "type": "string", "maxLength": 200000 },
                "original_name": { "type": ["string", "null"], "maxLength": 1000 },
                "file_created_at": { "type": ["string", "null"] },
                "expires_on": { "type": ["string", "null"] },
                "#,
                crate::commands::arrival::arrived_property!(),
                r#"
              }
            }"#
            ),
            Idempotency::Once,
            ADD,
            add,
        ),
        CommandDefinition::plain(
            "document.edit",
            "document",
            concat!(
                r#"{
              "type": "object",
              "required": ["id"],
              "additionalProperties": false,
              "properties": {
                "id": { "type": "string", "minLength": 1 },
                "body_text": { "type": "string" },
                "title": { "type": "string", "maxLength": 1000 },
                "expires_on": { "type": ["string", "null"] },
                "expected_rev": { "type": "integer", "minimum": 0 },
                "#,
                crate::commands::mention::pins_property!(),
                r#"
              }
            }"#
            ),
            Idempotency::Idempotent,
            EDIT,
            edit,
        ),
        CommandDefinition::plain(
            "document.replace",
            "document",
            r#"{
              "type": "object",
              "required": ["id", "blob"],
              "additionalProperties": false,
              "properties": {
                "id": { "type": "string", "minLength": 1 },
                "blob": { "type": "string", "minLength": 64, "maxLength": 64 },
                "size": { "type": "integer", "minimum": 0 },
                "media_type": { "type": "string", "minLength": 1 },
                "title": { "type": "string", "maxLength": 1000 },
                "extracted_text": { "type": "string", "maxLength": 200000 },
                "expires_on": { "type": ["string", "null"] }
              }
            }"#,
            Idempotency::Idempotent,
            REPLACE,
            replace,
        ),
        CommandDefinition::plain(
            "document.restore_version",
            "document",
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
    ]
}
