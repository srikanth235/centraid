use super::{CommandCondition, CommandCtx, CommandDefinition, Idempotency, document, entity};
use crate::bytes::{BlobError, BlobStore};
use crate::pdf::{self, Book, Change, Error, MAX_BYTES, Source};
use crate::{Result, Vault, blob, id};
use rusqlite::{Connection, params_from_iter};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

const PDF: &str = "application/pdf";
const SOURCES: usize = 32;

fn access_error(error: BlobError) -> Error {
    match error {
        BlobError::InvalidId(_) | BlobError::Corrupt { .. } => Error::Damaged,
        BlobError::NotFound { .. } | BlobError::Io { .. } => Error::Away,
    }
}

struct File {
    hash: String,
    size: i64,
    media_type: String,
    document: bool,
    rev: i64,
}

struct Inputs<'a> {
    files: BTreeMap<String, File>,
    store: &'a dyn BlobStore,
    remaining: usize,
}

impl<'a> Inputs<'a> {
    fn new<'s>(
        db: &Connection,
        store: Option<&'a (dyn BlobStore + Send + Sync)>,
        sources: impl Iterator<Item = &'s str>,
    ) -> Result<Self> {
        let ids = sources
            .map(|id| id::parse_id_bytes(id).map_err(|_| Error::Missing.into()))
            .collect::<Result<Vec<_>>>()?;
        if ids.is_empty() || ids.len() > SOURCES {
            return Err(Error::Large.into());
        }
        let binds = std::iter::repeat_n("?", ids.len())
            .collect::<Vec<_>>()
            .join(",");
        let sql = format!(
            "SELECT e.id, e.edit_version, b.hash, b.size,
                    coalesce(v.media_type,d.media_type,p.media_type), d.id IS NOT NULL
              FROM entity e
              LEFT JOIN document d ON e.id = d.id
              LEFT JOIN photo p ON e.id = p.id
              LEFT JOIN derivative v ON v.blob = coalesce(d.blob,p.blob) AND v.variant = 'preview'
                    AND coalesce(d.media_type,p.media_type) LIKE 'image/%'
              JOIN blob b ON b.hash = coalesce(v.out,d.blob,p.blob)
             WHERE e.id IN ({binds}) AND e.deleted_at IS NULL AND NOT {}",
            blob::sealed_condition("coalesce(d.blob,p.blob)")
        );
        let files = db
            .prepare(&sql)?
            .query_map(params_from_iter(ids), |r| {
                let hash = blob::encode_hash(&r.get::<_, Vec<u8>>(2)?);
                Ok((
                    id::get_id(r, 0)?,
                    File {
                        rev: r.get(1)?,
                        hash,
                        size: r.get(3)?,
                        media_type: blob::base_media_type(&r.get::<_, String>(4)?),
                        document: r.get(5)?,
                    },
                ))
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(Self {
            files,
            store: store.ok_or(Error::Away)?,
            remaining: MAX_BYTES,
        })
    }

    fn open(&mut self, id: &str, rev: i64, allow_picture: bool) -> Result<Book> {
        let file = self.files.get(id).ok_or(Error::Missing)?;
        if (!file.document && file.media_type == PDF) || (!allow_picture && file.media_type != PDF)
        {
            return Err(Error::Missing.into());
        }
        if rev < 0 || file.rev != rev {
            return Err(Error::Stale.into());
        }
        let size = usize::try_from(file.size).map_err(|_| Error::Damaged)?;
        self.remaining = self.remaining.checked_sub(size).ok_or(Error::Large)?;
        if self.store.size(&file.hash).map_err(access_error)? != size as u64 {
            return Err(Error::Damaged.into());
        }
        let bytes = self.store.get(&file.hash).map_err(access_error)?;
        if bytes.len() != size || blob::sniff_media_type(&bytes) != Some(&file.media_type) {
            return Err(Error::Damaged.into());
        }
        if file.media_type == PDF {
            return Ok(Book::load(&bytes)?);
        }
        if !file.media_type.starts_with("image/") {
            return Err(Error::Missing.into());
        }
        Ok(Book::picture(bytes)?)
    }

    fn source(&mut self, source: Source) -> Result<Book> {
        let mut book = self.open(&source.id, source.expected_rev, true)?;
        if let Some(pages) = source.pages {
            book.keep(&pages)?;
        }
        Ok(book)
    }
}

impl Vault {
    pub fn pdf_form(&self, id: &str, expected_rev: i64) -> Result<pdf::Form> {
        let mut inputs = self.read(|db| Inputs::new(db, self.blobs(), std::iter::once(id)))?;
        Ok(inputs
            .open(id, expected_rev, false)?
            .inspect(expected_rev)?)
    }
}

fn private(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    Ok(
        (!matches!(ctx.settling_as().actor, crate::history::Actor::Member))
            .then(|| Error::Private.to_string()),
    )
}

fn pre_create(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    if ctx.required_str("title")?.trim().is_empty() {
        return Ok(Some("Enter a name for the document.".to_owned()));
    }
    if entity::lookup(ctx.connection(), ctx.required_str("id")?)?.is_ok() {
        return Ok(Some("This document was already created.".to_owned()));
    }
    document::folder_refusal(ctx)
}

#[derive(Deserialize)]
struct Create {
    id: String,
    title: String,
    folder_id: Option<String>,
    sources: Vec<Source>,
}

fn create(ctx: &CommandCtx<'_, '_>) -> Result<Value> {
    let input = ctx.parse_input::<Create>().map_err(|_| Error::Invalid)?;
    let mut files = Inputs::new(
        ctx.connection(),
        ctx.blobs(),
        input.sources.iter().map(|s| s.id.as_str()),
    )?;
    let mut book = Book::new();
    for source in input.sources {
        let part = files.source(source)?;
        book.insert(book.page_count() as u32 + 1, part)?;
    }
    let output = book.write()?;
    let hash = files.store.put(&output)?;
    blob::stage(ctx.connection(), &hash, output.len() as i64)?;
    document::found(
        ctx,
        Some(&input.id),
        &input.title,
        &hash,
        PDF,
        input.folder_id.as_deref(),
    )?;
    Ok(json!({"id":input.id,"blob":hash}))
}

#[derive(Deserialize)]
struct Edit {
    id: String,
    expected_rev: i64,
    changes: Vec<Change>,
}

fn edit(ctx: &CommandCtx<'_, '_>) -> Result<Value> {
    let input = ctx.parse_input::<Edit>().map_err(|_| Error::Invalid)?;
    let points: usize = input
        .changes
        .iter()
        .map(|change| match change {
            Change::Pen { strokes, .. } => strokes.iter().map(Vec::len).sum(),
            Change::Signature { drawing, .. } => drawing.strokes.iter().map(Vec::len).sum(),
            _ => 0,
        })
        .sum();
    if points > pdf::MAX_POINTS {
        return Err(Error::Large.into());
    }
    let ids =
        std::iter::once(input.id.as_str()).chain(input.changes.iter().filter_map(|c| match c {
            Change::Insert { source, .. } => Some(source.id.as_str()),
            _ => None,
        }));
    let mut files = Inputs::new(ctx.connection(), ctx.blobs(), ids)?;
    let mut book = files.open(&input.id, input.expected_rev, false)?;
    for change in input.changes {
        match change {
            Change::Insert { at, source } => book.insert(at, files.source(source)?)?,
            op => book.change(op)?,
        }
    }
    let output = book.write()?;
    let hash = files.store.put(&output)?;
    let size = output.len();
    drop(output);
    ctx.end_quiet();
    let mut reply = (ctx.apply)(
        "document.replace",
        json!({"id":input.id,"blob":hash,"media_type":PDF,"size":size}),
    )?;
    reply["blob"] = hash.into();
    entity::with_rev(ctx, &input.id, reply)
}

fn signature(ctx: &CommandCtx<'_, '_>) -> Result<Value> {
    let key = ctx
        .principal
        .signature_key
        .as_ref()
        .ok_or(Error::Signature)?;
    let rev = ctx.input["expected_rev"].as_i64().ok_or(Error::Invalid)?;
    pdf::set_signature(ctx.connection(), key, rev, ctx.optional_str("sealed"))
}

const MEMBER: CommandCondition = CommandCondition {
    predicate: "pdf_member",
    check: private,
};

#[must_use]
pub fn definitions() -> Vec<CommandDefinition> {
    vec![
        CommandDefinition {
            sealed_input: &["changes"],
            ..CommandDefinition::plain(
                "document.edit_pdf",
                "document",
                r#"{
                "type":"object","required":["id","expected_rev","changes"],"additionalProperties":false,
                "properties":{"id":{"type":"string","minLength":1},
                  "expected_rev":{"type":"integer","minimum":0},
                  "changes":{"type":"array","minItems":1,"maxItems":256,"items":{
                    "type":"object","required":["op"],"properties":{"op":{"enum":[
                      "highlight","pen","text","signature","fill","turn","move","remove","insert"
                    ]}}
                  }}}
            }"#,
                Idempotency::Once,
                &[MEMBER, entity::STALE_GUARD[0], entity::STALE_GUARD[1]],
                edit,
            )
        },
        CommandDefinition::plain(
            "document.create_pdf",
            "document",
            r#"{
            "type":"object","required":["id","title","sources"],"additionalProperties":false,
            "properties":{"id":{"type":"string","minLength":1},
              "title":{"type":"string","maxLength":1000},"folder_id":{"type":["string","null"]},
              "sources":{"type":"array","minItems":1,"maxItems":32,"items":{"type":"object",
                "required":["id","expected_rev"],"additionalProperties":false,"properties":{
                  "id":{"type":"string","minLength":1},"expected_rev":{"type":"integer","minimum":0},
                  "pages":{"type":["array","null"],"minItems":1,"maxItems":512,"items":{"type":"integer","minimum":1}}
                }}}}
        }"#,
            Idempotency::Once,
            &[
                MEMBER,
                CommandCondition {
                    predicate: "pdf_new_document",
                    check: pre_create,
                },
            ],
            create,
        ),
        CommandDefinition {
            sealed_input: &["sealed"],
            ..CommandDefinition::plain(
                "document.set_signature",
                "document",
                r#"{
                "type":"object","required":["expected_rev","sealed"],"additionalProperties":false,
                "properties":{"expected_rev":{"type":"integer","minimum":0},
                  "sealed":{"type":["string","null"],"maxLength":524288}}
            }"#,
                Idempotency::Idempotent,
                &[MEMBER],
                signature,
            )
        },
    ]
}
