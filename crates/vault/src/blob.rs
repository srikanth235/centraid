//! The blob plane: the vault's claim on bytes, and what is derived from them.
//!
//! A `blob` row is the vault's claim on bytes the content store names by the
//! same BLAKE3 hash ([`content_digest`]); a `derivative` is something computed
//! from a blob (a thumbnail, extracted text, a caption). Nothing else in the
//! vault holds a hash: every column that does is a foreign key into
//! `blob(hash)`, so
//!
//! - **the engine refuses to delete a referenced blob**, and a trashed
//!   document's bytes survive until its purge, because trash keeps references
//!   alive;
//! - **garbage collection is one question** ([`Vault::collect_blobs`]): which
//!   blob does no foreign key name? It is asked of `PRAGMA foreign_key_list`
//!   over every table, so nothing keeps a list of renting columns, and a new
//!   table that rents a blob is collected correctly the day it is created
//!   ([#1135](https://github.com/srikanth235/centraid/issues/1135)).
//!
//! A reference that *cascades* does not keep its target alive (a derivative
//! does not keep the original it was cut from); only a plain reference does.
//!
//! **A blob an earlier version names is never collected while its entity lives.** A version names
//! its blobs as `revision_blob` rows, and that foreign key keeps them. The row is written when the
//! commit settles, after the command's own writes, so a command that replaced a blob and collected
//! the old one in the same commit would delete the blob a moment before the version that names it
//! is written, and the commit would fail. Collecting therefore leaves alone every blob the
//! pending versions of the entities that still exist will name ([`open_pending_snapshot`]); the next
//! collection finds it kept by its `revision_blob` row.
//!
//! **A sealed file** (a Locker item's file field: bytes already encrypted under the Locker key
//! before they reach the store) is never given a derivative ([`is_sealed`]), is always part of a
//! backup, and is never offered to be freed from the phone ([`sealed_hashes`]).

use rusqlite::{Connection, OptionalExtension};

use crate::bytes::Located;
use crate::error::{Result, VaultError};
use crate::file::Vault;

/// The BLAKE3 hash of some bytes, as the 64 lowercase hex characters `blob.hash` holds.
#[must_use]
pub fn content_digest(bytes: &[u8]) -> String {
    hex::encode(blake3::hash(bytes).as_bytes())
}

/// Whether this is the spelling of a hash `blob.hash` accepts.
#[must_use]
pub fn is_hash(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// Decode a 64 lowercase hex hash into its 32-byte `blob.hash` storage form.
#[must_use]
pub fn decode_hash(text: &str) -> Option<[u8; 32]> {
    if !is_hash(text) {
        return None;
    }
    let mut out = [0u8; 32];
    hex::decode_to_slice(text, &mut out).ok()?;
    Some(out)
}

/// Encode raw hash bytes into the 64 lowercase hex form used at JSON/FFI/human boundaries.
#[must_use]
pub fn encode_hash(bytes: &[u8]) -> String {
    hex::encode(bytes)
}

/// Decode a 64 lowercase hex hash or return [`VaultError::InvalidInput`].
///
/// # Errors
/// [`VaultError::InvalidInput`] when `text` is not 64 lowercase hex characters.
pub fn require_hash(name: &str, text: &str) -> Result<[u8; 32]> {
    decode_hash(text).ok_or_else(|| VaultError::InvalidInput {
        name: name.to_owned(),
        detail: "a content hash is 64 lowercase hex characters".to_owned(),
    })
}

/// Media types a surface must never EMBED, whatever else is known about them:
/// each can carry script that would run with the app's own reach.
pub const NEVER_INLINE: [&str; 3] = ["text/html", "application/xhtml+xml", "image/svg+xml"];

/// The media type with its parameters stripped and lowercased.
///
/// `text/html; charset=utf-8` is `text/html`, and a comparison that missed the
/// parameter would let the one type [`NEVER_INLINE`] exists for through.
#[must_use]
pub fn base_media_type(media_type: &str) -> String {
    media_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
}

#[must_use]
pub fn extension_for(media_type: &str) -> Option<&'static str> {
    Some(match base_media_type(media_type).as_str() {
        "application/pdf" => "pdf",
        "text/plain" => "txt",
        "text/markdown" | "text/x-markdown" => "md",
        "text/csv" => "csv",
        "application/json" => "json",
        "image/jpeg" => "jpg",
        "image/png" => "png",
        "image/heic" => "heic",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "audio/mpeg" => "mp3",
        "audio/mp4" | "audio/x-m4a" => "m4a",
        "video/mp4" => "mp4",
        "video/quicktime" => "mov",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" => "xlsx",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document" => "docx",
        "application/vnd.openxmlformats-officedocument.presentationml.presentation" => "pptx",
        _ => return None,
    })
}

/// Whether this media type may ever be served inline.
#[must_use]
pub fn may_serve_inline(media_type: &str) -> bool {
    !media_type.is_empty() && !NEVER_INLINE.contains(&base_media_type(media_type).as_str())
}

/// Sniff a media type from a bounded leading byte prefix (`<= 4 KiB`), catching binary magic and
/// HTML/SVG anti-spoofing payloads. Returns `None` when the prefix is ambiguous or empty.
#[must_use]
pub fn sniff_media_type(bytes: &[u8]) -> Option<&'static str> {
    let prefix = &bytes[..bytes.len().min(4096)];
    if prefix.is_empty() {
        return None;
    }
    if prefix.starts_with(b"%PDF-") {
        return Some("application/pdf");
    }
    if prefix.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        return Some("image/png");
    }
    if prefix.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some("image/jpeg");
    }
    if prefix.len() >= 12 && &prefix[..4] == b"RIFF" && &prefix[8..12] == b"WEBP" {
        return Some("image/webp");
    }
    if prefix.starts_with(b"GIF87a") || prefix.starts_with(b"GIF89a") {
        return Some("image/gif");
    }
    if prefix.starts_with(b"PK\x03\x04") {
        return Some("application/zip");
    }
    if let Ok(text) = std::str::from_utf8(prefix) {
        let trimmed = text.trim_start().to_ascii_lowercase();
        if trimmed.starts_with("<svg") || (trimmed.starts_with("<?xml") && trimmed.contains("<svg"))
        {
            return Some("image/svg+xml");
        }
        if trimmed.starts_with("<!doctype html")
            || trimmed.starts_with("<html")
            || trimmed.starts_with("<script")
        {
            return Some("text/html");
        }
        let printable = prefix
            .iter()
            .all(|&b| b == b'\n' || b == b'\r' || b == b'\t' || (b >= 0x20 && b != 0x7F));
        if printable {
            return Some("text/plain");
        }
    }
    None
}

/// Resolve the stored media type using content sniffing over at most 4 KiB from `blobs` when the
/// bytes are available. Always overrides `application/octet-stream` / empty declarations, and
/// rejects spoofed declarations contradicted by binary magic or HTML/SVG markup.
#[must_use]
pub fn resolve_media_type(
    blobs: Option<&(dyn crate::bytes::BlobStore + Send + Sync)>,
    hash: &str,
    declared: &str,
) -> String {
    let base = base_media_type(declared);
    let Some(store) = blobs else {
        return if base.is_empty() {
            "application/octet-stream".to_owned()
        } else {
            declared.trim().to_owned()
        };
    };
    let Some(sniffed) = store.get(hash).ok().and_then(|b| sniff_media_type(&b)) else {
        return if base.is_empty() {
            "application/octet-stream".to_owned()
        } else {
            declared.trim().to_owned()
        };
    };
    if base.is_empty() || base == "application/octet-stream" {
        return sniffed.to_owned();
    }
    if NEVER_INLINE.contains(&sniffed) && sniffed != base {
        return sniffed.to_owned();
    }
    let sniffed_binary = matches!(
        sniffed,
        "application/pdf" | "image/png" | "image/jpeg" | "image/webp" | "image/gif"
    );
    if sniffed_binary && sniffed != base {
        return sniffed.to_owned();
    }
    if sniffed == "application/zip"
        && !base.starts_with("application/vnd.openxmlformats-officedocument.")
        && base != "application/zip"
    {
        return sniffed.to_owned();
    }
    declared.trim().to_owned()
}

/// Bytes this device holds, declared by whoever is staging them: the hash is
/// verified absolutely by the store that wrote them, the size is the caller's
/// reading of its own bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NeededBytes {
    /// 64 lowercase hex: the BLAKE3 root hash.
    pub hash: String,
    pub byte_size: i64,
}

/// A derivative the shell rendered and this device holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StagedDerivative {
    /// The derivative's own hash, 64 lowercase hex.
    pub hash: String,
    pub byte_size: i64,
    pub media_type: String,
    /// `thumb`, `preview` or `poster`.
    pub variant: String,
    /// The hash of the original it was rendered from.
    pub variant_of: String,
}

/// How large a surface draws a picture, which decides the derivative that is answered for it: a
/// tile takes the thumbnail, anything larger the preview.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PictureSize {
    Full,
    Tile,
}

/// Where one blob's bytes are, and how its reader reads them.
///
/// At most one of [`Self::path`] and [`Self::os_ref`] is set: the bytes are in
/// the app's own store, or in the operating system's library, or not on this
/// device at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlobLocation {
    pub hash: String,
    /// The file, when this device's content store holds the bytes.
    pub path: Option<std::path::PathBuf>,
    /// The operating system library's identifier for the bytes, when the
    /// library holds them and the store does not (#1080 ruling 6). Only the
    /// shell can open it.
    pub os_ref: Option<String>,
    /// What the reader said these bytes are.
    pub media_type: String,
    pub byte_size: i64,
    /// Whether a surface may EMBED this rather than only offer it.
    pub embeddable: bool,
    /// A member-facing sentence, set only when the bytes are on no path and
    /// in no library.
    pub absent_reason: String,
    /// The derivative answered in place of the item's own bytes (`preview`,
    /// `poster` or `thumb`), only ever from [`Vault::picture_location`].
    pub stand_in: Option<String>,
    /// The derivative kept here of a photograph the operating system's library holds, for a
    /// surface to draw when the library does not answer.
    pub kept: Option<std::path::PathBuf>,
}

/// Claim these bytes, if they are not claimed already. Returns whether a row
/// was added.
///
/// # Errors
/// [`VaultError::InvalidInput`] for a hash that is not 64 lowercase hex, a
/// negative size, or a hash already claimed at another size (the same bytes
/// have one size).
pub fn stage(connection: &Connection, hash: &str, size: i64) -> Result<bool> {
    let hash_bytes = require_hash("hash", hash)?;
    if size < 0 {
        return Err(VaultError::InvalidInput {
            name: "size".to_owned(),
            detail: "bytes cannot have a negative size".to_owned(),
        });
    }
    let held: Option<i64> = connection
        .query_row(
            "SELECT size FROM blob WHERE hash = ?1",
            [hash_bytes.as_slice()],
            |row| row.get(0),
        )
        .optional()?;
    match held {
        Some(held) if held != size => Err(VaultError::InvalidInput {
            name: "size".to_owned(),
            detail: format!("these bytes are already held at {held} bytes, not {size}"),
        }),
        Some(_) => Ok(false),
        None => {
            connection.execute(
                "INSERT INTO blob (hash, size) VALUES (?1, ?2)",
                rusqlite::params![hash_bytes.as_slice(), size],
            )?;
            Ok(true)
        }
    }
}

/// Write a derivative of a blob, replacing the variant's earlier one.
///
/// `out` is the derivative's own bytes, claimed here with their size; a
/// derivative that is text, a caption or a hash is stored in the row and has
/// none.
///
/// # Errors
/// [`VaultError::InvalidInput`] when the blob it is of is not claimed yet.
pub fn write_derivative(
    connection: &Connection,
    now: &str,
    blob: &str,
    variant: &str,
    out: Option<(&str, i64, &str)>,
    text: Option<&str>,
) -> Result<()> {
    let Some(blob_bytes) = decode_hash(blob) else {
        return Err(VaultError::InvalidInput {
            name: "blob".to_owned(),
            detail: "the bytes this is derived from are not held here yet".to_owned(),
        });
    };
    let known: i64 = connection.query_row(
        "SELECT COUNT(*) FROM blob WHERE hash = ?1",
        [blob_bytes.as_slice()],
        |row| row.get(0),
    )?;
    if known == 0 {
        return Err(VaultError::InvalidInput {
            name: "blob".to_owned(),
            detail: "the bytes this is derived from are not held here yet".to_owned(),
        });
    }
    if is_sealed(connection, blob)? {
        return Err(VaultError::InvalidInput {
            name: "blob".to_owned(),
            detail:
                "a sealed file is only ever bytes under the Locker key: nothing is made from it"
                    .to_owned(),
        });
    }
    let out_bytes = if let Some((hash, size, _)) = out {
        stage(connection, hash, size)?;
        Some(require_hash("out", hash)?)
    } else {
        None
    };
    let now_ms = crate::clock::parse_iso_ms(now).ok_or_else(|| VaultError::InvalidInput {
        name: "created_at".to_owned(),
        detail: "not an ISO-8601 UTC instant".to_owned(),
    })?;
    connection.execute(
        "INSERT INTO derivative (blob, variant, out, media_type, text, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT (blob, variant) DO UPDATE SET
           out = excluded.out, media_type = excluded.media_type, text = excluded.text,
           created_at = excluded.created_at",
        rusqlite::params![
            blob_bytes.as_slice(),
            variant,
            out_bytes.as_ref().map(<[u8; 32]>::as_slice),
            out.map(|(_, _, media_type)| media_type),
            text,
            now_ms
        ],
    )?;
    Ok(())
}

/// Every `(table, column)` that holds a hash: the foreign keys into `blob(hash)`,
/// read from the file, with whether the reference keeps its target alive.
///
/// The one fact the plane is built on. A reference that cascades does not keep
/// a blob alive; a plain one does.
pub fn references(connection: &Connection) -> Result<Vec<BlobReference>> {
    let tables: Vec<String> = connection
        .prepare(
            "SELECT name FROM sqlite_master
              WHERE type = 'table' AND sql NOT LIKE 'CREATE VIRTUAL%'
                AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\'
              ORDER BY name",
        )?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut found = Vec::new();
    for table in tables {
        // `PRAGMA foreign_key_list`: id, seq, table, from, to, on_update, on_delete, match.
        let mut statement = connection.prepare(&format!(
            "PRAGMA foreign_key_list({})",
            crate::log::quoted(&table)
        ))?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(6)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (target, column, on_delete) in rows {
            if target == "blob" {
                found.push(BlobReference {
                    table: table.clone(),
                    column,
                    keeps_alive: on_delete != "CASCADE",
                });
            }
        }
    }
    Ok(found)
}

/// One column that holds a hash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlobReference {
    pub table: String,
    pub column: String,
    /// Whether a row here stops its blob being collected.
    pub keeps_alive: bool,
}

/// Open a read-only WAL snapshot connection when inside a write transaction so mid-commit blob
/// collection can see blobs that a pending revision will claim at settle time.
fn open_pending_snapshot(connection: &Connection) -> Result<Option<Connection>> {
    if connection.is_autocommit() {
        return Ok(None);
    }
    crate::history::open_snapshot(connection)
}

/// The SQL fragment naming a sealed file: a blob a Locker item's file field rents now, or a version
/// of one named in a Locker field's slot.
pub(crate) fn sealed_condition(hash_expression: &str) -> String {
    let field_slot =
        crate::history::blob_slot("locker_item_field", "value_blob").map_or("field", |slot| {
            match slot.slot {
                crate::history::SlotName::One(name) | crate::history::SlotName::PerRow(name) => {
                    name
                }
            }
        });
    format!(
        "(EXISTS (SELECT 1 FROM locker_item_field f WHERE f.value_blob = {hash_expression})
          OR EXISTS (SELECT 1 FROM revision_blob rb
                      WHERE rb.blob = {hash_expression} AND rb.slot LIKE '{field_slot}:%'))"
    )
}

/// Whether `hash` is a sealed file: bytes a Locker item's file field holds (or held in an earlier
/// version). Nothing is ever derived from one, and none is ever freed from the phone.
///
/// # Errors
/// SQLite's refusal.
pub fn is_sealed(connection: &Connection, hash: &str) -> Result<bool> {
    let Some(bytes) = decode_hash(hash) else {
        return Ok(false);
    };
    Ok(connection.query_row(
        &format!("SELECT {}", sealed_condition("?1")),
        [bytes.as_slice()],
        |row| row.get(0),
    )?)
}

/// Every sealed file the vault holds, as hashes: what no pass may free from the phone (the core's
/// "free up space" never offers these, as it never offers a kept album's originals).
///
/// # Errors
/// SQLite's refusal.
pub fn sealed_hashes(connection: &Connection) -> Result<std::collections::BTreeSet<String>> {
    let sql = format!(
        "SELECT b.hash FROM blob b WHERE {} ORDER BY b.hash",
        sealed_condition("b.hash")
    );
    Ok(connection
        .prepare(&sql)?
        .query_map([], |row| Ok(encode_hash(&row.get::<_, Vec<u8>>(0)?)))?
        .collect::<rusqlite::Result<_>>()?)
}

/// Delete every blob no foreign key keeps alive; returns the hashes, so the
/// caller can delete the bytes the store holds under them.
///
/// Repeats until a pass finds none: a blob collected can take its derivatives
/// with it (the reference cascades), and those derivatives' own bytes are then
/// unreferenced in their turn.
pub fn collect(connection: &Connection) -> Result<Vec<String>> {
    collect_up_to(connection, usize::MAX)
}

/// **Collect only these blobs, if nothing names them**: a derivative's replaced file, which a
/// thumbnail write releases, is the one blob whose claim can have lapsed, so asking about it costs
/// one lookup per table that points at a blob and not a walk of the library (#1191, V20).
/// Returns the hashes it collected.
pub fn collect_hashes(connection: &Connection, hashes: &[String]) -> Result<Vec<String>> {
    if hashes.is_empty() {
        return Ok(Vec::new());
    }
    let unclaimed = references(connection)?
        .into_iter()
        .filter(|reference| reference.keeps_alive)
        .map(|r| {
            format!(
                "NOT EXISTS (SELECT 1 FROM {} WHERE {} = b.hash)",
                crate::log::quoted(&r.table),
                crate::log::quoted(&r.column)
            )
        })
        .collect::<Vec<_>>()
        .join(" AND ");
    let sql = format!("SELECT hash FROM blob b WHERE b.hash = ?1 AND {unclaimed}");
    let snapshot = open_pending_snapshot(connection)?;
    let mut collected = Vec::new();
    for hash in hashes {
        let Some(hash_bytes) = decode_hash(hash) else {
            continue;
        };
        let doomed: Option<Vec<u8>> = connection
            .query_row(&sql, [hash_bytes.as_slice()], |row| row.get(0))
            .optional()?;
        if let Some(doomed_bytes) = doomed {
            let doomed_hex = encode_hash(&doomed_bytes);
            if let Some(ref snap) = snapshot
                && crate::history::is_pending_blob(connection, snap, &doomed_hex)?
            {
                continue;
            }
            connection.execute(
                "DELETE FROM blob WHERE hash = ?1",
                [doomed_bytes.as_slice()],
            )?;
            collected.push(doomed_hex);
        }
    }
    Ok(collected)
}

/// Among previously collected hashes, which have no keeping reference in the current database
/// state? Used after a successful commit immediately before deleting device files: another
/// operation in an outer transaction (or a later commit) may have claimed the same bytes again.
pub(crate) fn unclaimed_hashes(connection: &Connection, hashes: &[String]) -> Result<Vec<String>> {
    if hashes.is_empty() {
        return Ok(Vec::new());
    }
    let unclaimed = references(connection)?
        .into_iter()
        .filter(|reference| reference.keeps_alive)
        .map(|reference| {
            format!(
                "NOT EXISTS (SELECT 1 FROM {} WHERE {} = ?1)",
                crate::log::quoted(&reference.table),
                crate::log::quoted(&reference.column)
            )
        })
        .collect::<Vec<_>>()
        .join(" AND ");
    let sql = if unclaimed.is_empty() {
        "SELECT 1".to_owned()
    } else {
        format!("SELECT {unclaimed}")
    };
    let mut found = Vec::new();
    for hash in hashes {
        let Some(hash_bytes) = decode_hash(hash) else {
            continue;
        };
        let no_reference: bool =
            connection.query_row(&sql, [hash_bytes.as_slice()], |row| row.get(0))?;
        if no_reference {
            found.push(hash.clone());
        }
    }
    Ok(found)
}

/// [`collect`], stopping once `limit` blobs are collected (a chunk may take it a little over):
/// the launch pass collects what it released a bounded piece at a time, holding the vault for a
/// piece and not for a library's worth. Fewer than `limit` collected means nothing is left.
pub fn collect_up_to(connection: &Connection, limit: usize) -> Result<Vec<String>> {
    let keeping: Vec<BlobReference> = references(connection)?
        .into_iter()
        .filter(|reference| reference.keeps_alive)
        .collect();
    let unclaimed = keeping
        .iter()
        .map(|r| {
            format!(
                "NOT EXISTS (SELECT 1 FROM {} WHERE {} = b.hash)",
                crate::log::quoted(&r.table),
                crate::log::quoted(&r.column)
            )
        })
        .collect::<Vec<_>>()
        .join(" AND ");
    let sql =
        format!("SELECT hash FROM blob b WHERE {unclaimed} AND b.hash > ?2 ORDER BY hash LIMIT ?1");
    let snapshot = open_pending_snapshot(connection)?;
    let mut collected = Vec::new();
    let mut after: Vec<u8> = Vec::new();
    loop {
        let room = limit.saturating_sub(collected.len());
        if room == 0 {
            return Ok(collected);
        }
        let doomed: Vec<Vec<u8>> = connection
            .prepare(&sql)?
            .query_map(
                rusqlite::params![i64::try_from(room).unwrap_or(i64::MAX), after.as_slice()],
                |row| row.get::<_, Vec<u8>>(0),
            )?
            .collect::<rusqlite::Result<_>>()?;
        if doomed.is_empty() {
            return Ok(collected);
        }
        if let Some(last) = doomed.last() {
            after.clone_from(last);
        }
        for hash_bytes in doomed {
            let hash_hex = encode_hash(&hash_bytes);
            if let Some(ref snap) = snapshot
                && crate::history::is_pending_blob(connection, snap, &hash_hex)?
            {
                continue;
            }
            connection.execute("DELETE FROM blob WHERE hash = ?1", [hash_bytes.as_slice()])?;
            collected.push(hash_hex);
        }
    }
}

impl Vault {
    /// Whether a person's photo names these bytes at this size.
    ///
    /// # Errors
    /// SQLite's refusal.
    pub fn holds_avatar(&self, hash: &[u8; 32], size: i64) -> Result<bool> {
        self.read(|connection| {
            Ok(connection.query_row(
                "SELECT EXISTS (SELECT 1 FROM person p JOIN blob b ON b.hash = p.avatar
                  WHERE p.avatar = ?1 AND b.size = ?2)",
                rusqlite::params![hash.as_slice(), size],
                |row| row.get(0),
            )?)
        })
    }

    /// Claim bytes this device now HOLDS, so the command that names them can
    /// point a row at them.
    ///
    /// Idempotent: a hash already claimed is left as it is. Returns how many
    /// rows were added.
    pub fn stage_bytes(&self, staged: &[NeededBytes]) -> Result<usize> {
        if staged.is_empty() {
            return Ok(0);
        }
        let outcome = self.commit(|tx| {
            tx.set_producer("blob.stage");
            let mut added = 0usize;
            for need in staged {
                added += usize::from(stage(tx.connection(), &need.hash, need.byte_size)?);
            }
            Ok(added)
        })?;
        Ok(outcome.value)
    }

    /// The derivatives the vault has rows for, of the blob `original`:
    /// `(variant, the derivative's own hash)`, a thumbnail and a preview. A
    /// restored vault holds every one of these with the rows it came back in,
    /// so a shell that streams the original again need not render them.
    pub fn derivatives_of(&self, original: &str) -> Result<Vec<(String, String)>> {
        let Some(original_bytes) = decode_hash(original) else {
            return Ok(Vec::new());
        };
        self.read(|connection| {
            let mut statement = connection.prepare(
                "SELECT variant, out FROM derivative
                  WHERE blob = ?1 AND variant IN ('thumb', 'preview') AND out IS NOT NULL
                  ORDER BY variant",
            )?;
            let rows = statement
                .query_map([original_bytes.as_slice()], |row| {
                    Ok((row.get(0)?, encode_hash(&row.get::<_, Vec<u8>>(1)?)))
                })?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    /// Record a DERIVATIVE the shell rendered and this device now holds: a
    /// thumbnail, a preview or a poster of the blob `variant_of` names. The
    /// platform decoder renders what the Rust fallback cannot (HEIC, RAW, a
    /// video's poster), so the shell renders and stages it and the core keeps
    /// it as its own file, sealed like any other. One variant holds one file.
    ///
    /// # Errors
    /// [`VaultError::InvalidInput`] for a variant whose lookup row is not a file (`has_out`), a
    /// malformed hash, an original not held yet, or a sealed file.
    pub fn stage_derivative(&self, derivative: &StagedDerivative) -> Result<()> {
        self.stage_import(&[], std::slice::from_ref(derivative))
    }

    /// [`Self::stage_bytes`] and [`Self::stage_derivative`] for one group, in one commit: all of
    /// it is claimed or none.
    ///
    /// # Errors
    /// As those two.
    pub fn stage_import(
        &self,
        staged: &[NeededBytes],
        derivatives: &[StagedDerivative],
    ) -> Result<()> {
        for derivative in derivatives {
            self.require_picture(&derivative.variant)?;
        }
        let now = self.clock().now_text();
        self.commit(|tx| {
            tx.set_producer(if staged.is_empty() {
                "derivative.write"
            } else {
                "blob.stage"
            });
            for need in staged {
                stage(tx.connection(), &need.hash, need.byte_size)?;
            }
            for derivative in derivatives {
                write_derivative(
                    tx.connection(),
                    &now,
                    &derivative.variant_of,
                    &derivative.variant,
                    Some((
                        &derivative.hash,
                        derivative.byte_size,
                        &derivative.media_type,
                    )),
                    None,
                )?;
            }
            Ok(())
        })?;
        Ok(())
    }

    // A staged derivative is a picture the shell rendered, so its variant is one whose
    // lookup row says it is a file (`has_out`): the table says which, not a list kept here.
    fn require_picture(&self, variant: &str) -> Result<()> {
        let is_file: bool = self.read(|connection| {
            Ok(connection
                .query_row(
                    "SELECT has_out = 1 FROM derivative_variant WHERE code = ?1",
                    [variant],
                    |row| row.get(0),
                )
                .optional()?
                .unwrap_or(false))
        })?;
        if is_file {
            return Ok(());
        }
        Err(VaultError::InvalidInput {
            name: "tier".to_owned(),
            detail: format!("`{variant}` is not a kind of picture a derivative holds"),
        })
    }

    /// Collect the blobs nothing names ([`collect`]), in a commit of their own.
    /// Returns the hashes; deleting their bytes from the store is the caller's.
    pub fn collect_blobs(&self) -> Result<Vec<String>> {
        Ok(self
            .commit(|tx| {
                tx.set_producer("blob.collect");
                collect(tx.connection())
            })?
            .value)
    }

    /// Locate the bytes a grid cell or a row stands for, by what the surface has:
    /// the id of a photograph, document, or note attachment, or a blob's own hash.
    ///
    /// The media type is the row's, or (for a bare hash) the one of whatever
    /// rents the bytes, so a reader that only holds an id still learns whether it
    /// may embed them. An id that is neither is a state, not a fault: "this item
    /// is not here".
    pub fn content_location(&self, id: &str) -> Result<BlobLocation> {
        self.locate_item(id, None)
    }

    /// [`Self::content_location`] for a surface that draws a picture. A derivative is answered in
    /// place of the item's own bytes and named by [`BlobLocation::stand_in`] when the surface is a
    /// [`PictureSize::Tile`], when the bytes are a video, or when they are not on this device (a
    /// restore brings the derivatives back before the original): for a tile the thumbnail first,
    /// else the preview, else the poster, else the thumbnail. A photograph the operating system's
    /// library holds is still answered there for a [`PictureSize::Full`], with the derivative in
    /// [`BlobLocation::kept`]. A reader that hands the bytes on (an export, a share) asks
    /// [`Self::content_location`], which never answers a derivative.
    pub fn picture_location(&self, id: &str, size: PictureSize) -> Result<BlobLocation> {
        self.locate_item(id, Some(size))
    }

    fn locate_item(&self, id: &str, picture: Option<PictureSize>) -> Result<BlobLocation> {
        type Found = (
            Vec<u8>,
            String,
            Option<i64>,
            Option<Vec<u8>>,
            Option<String>,
            Option<String>,
            Option<i64>,
        );
        let id_bytes = crate::id::try_parse_id_bytes(id);
        let hash_bytes = decode_hash(id);
        let found: Option<Found> = self.read(|connection| {
            Ok(connection
                .query_row(
                    "WITH found (hash, media_type) AS (
                       SELECT blob, media_type FROM photo WHERE id = ?1
                       UNION ALL SELECT blob, media_type FROM document WHERE id = ?1
                       UNION ALL SELECT blob, media_type FROM note_asset WHERE id = ?1
                       UNION ALL SELECT b.hash,
                            COALESCE((SELECT media_type FROM derivative WHERE out = b.hash LIMIT 1),
                                     (SELECT media_type FROM photo WHERE blob = b.hash LIMIT 1),
                                     (SELECT media_type FROM document WHERE blob = b.hash LIMIT 1),
                                     (SELECT media_type FROM note_asset WHERE blob = b.hash
                                        ORDER BY id LIMIT 1),
                                     (SELECT 'image/jpeg' FROM person WHERE avatar = b.hash LIMIT 1),
                                     '')
                         FROM blob b WHERE b.hash = ?2
                       LIMIT 1
                     ),
                     stand_in (out, media_type, variant, size) AS (
                       SELECT d.out, d.media_type, d.variant, b.size
                         FROM photo p
                         JOIN derivative d ON d.blob = p.blob
                         JOIN blob b ON b.hash = d.out
                        WHERE ?3 AND p.id = ?1 AND d.variant IN ('preview', 'poster', 'thumb')
                        ORDER BY CASE d.variant
                                   WHEN CASE WHEN ?4 THEN 'thumb' ELSE 'preview' END THEN 0
                                   WHEN 'preview' THEN 1 WHEN 'poster' THEN 2 ELSE 3 END
                        LIMIT 1
                     )
                     SELECT f.hash, f.media_type, (SELECT size FROM blob WHERE hash = f.hash),
                            s.out, s.media_type, s.variant, s.size
                       FROM found f LEFT JOIN stand_in s",
                    rusqlite::params![
                        id_bytes,
                        hash_bytes.as_ref().map(<[u8; 32]>::as_slice),
                        picture.is_some(),
                        picture == Some(PictureSize::Tile)
                    ],
                    |row| {
                        Ok((
                            row.get(0)?,
                            row.get(1)?,
                            row.get(2)?,
                            row.get(3)?,
                            row.get(4)?,
                            row.get(5)?,
                            row.get(6)?,
                        ))
                    },
                )
                .optional()?)
        })?;
        let Some((hash, media_type, size, stand_out, stand_type, stand_variant, stand_size)) =
            found
        else {
            return Ok(BlobLocation {
                hash: id.to_owned(),
                path: None,
                os_ref: None,
                media_type: String::new(),
                byte_size: 0,
                embeddable: false,
                absent_reason: "Centraid does not have this item.".to_owned(),
                stand_in: None,
                kept: None,
            });
        };
        let mut drawn = match (stand_out, stand_type, stand_variant) {
            (Some(out), Some(out_type), Some(variant)) => {
                let stand = self.place(&encode_hash(&out), &out_type, stand_size);
                stand.path.is_some().then_some(BlobLocation {
                    stand_in: Some(variant),
                    ..stand
                })
            }
            _ => None,
        };
        let small = picture == Some(PictureSize::Tile) || media_type.starts_with("video/");
        let mut location = match drawn.take_if(|_| small) {
            Some(drawn) => drawn,
            None => self.place(&encode_hash(&hash), &media_type, size),
        };
        if let Some(drawn) = drawn {
            if location.os_ref.is_some() {
                location.kept = drawn.path;
            } else if location.path.is_none() {
                location = drawn;
            }
        }
        location.hash = id.to_owned();
        Ok(location)
    }

    /// Locate one blob's bytes for the reader that knows what they are.
    ///
    /// Never an `Err` for "the bytes are not here": that is a state a grid
    /// draws, with a sentence, and a failed read would take a whole screenful
    /// down over one missing cell. `Err` is reserved for the vault itself being
    /// unreadable.
    pub fn blob_location(&self, hash: &str, media_type: &str) -> Result<BlobLocation> {
        let size: Option<i64> = decode_hash(hash)
            .map(|bytes| {
                self.read(|connection| {
                    Ok(connection
                        .query_row(
                            "SELECT size FROM blob WHERE hash = ?1",
                            [bytes.as_slice()],
                            |row| row.get(0),
                        )
                        .ok())
                })
            })
            .transpose()?
            .flatten();
        Ok(self.place(hash, media_type, size))
    }

    /// Where one blob's bytes are, given its row's `size` (`None` when the
    /// vault has no row for it).
    fn place(&self, hash: &str, media_type: &str, size: Option<i64>) -> BlobLocation {
        let embeddable = may_serve_inline(media_type);
        let absent = |reason: &str| BlobLocation {
            hash: hash.to_owned(),
            path: None,
            os_ref: None,
            media_type: media_type.to_owned(),
            byte_size: 0,
            embeddable,
            absent_reason: reason.to_owned(),
            stand_in: None,
            kept: None,
        };
        let Some(byte_size) = size else {
            // "Not in this vault" rather than "not on this device": a phone
            // missing the ROW is a different problem from one missing the
            // bytes, and telling a member to wait for a sync that will never
            // mention it is worse than saying nothing.
            return absent("Centraid does not have this item.");
        };
        let Some(blobs) = self.blobs() else {
            return absent("This copy of Centraid has no file store.");
        };
        let held = |path, os_ref| BlobLocation {
            hash: hash.to_owned(),
            path,
            os_ref,
            media_type: media_type.to_owned(),
            byte_size,
            embeddable,
            absent_reason: String::new(),
            stand_in: None,
            kept: None,
        };
        match blobs.locate(hash) {
            Ok(Located::Store(path)) => held(Some(path), None),
            // THE LIBRARY HOLDS IT, and the phone never copied it in (#1080
            // ruling 6): the bytes are on this device, so nothing is absent;
            // the shell opens them by the library's own identifier.
            Ok(Located::OsLibrary(os_ref)) => held(None, Some(os_ref)),
            // A ROW WITHOUT ITS BYTES ON THIS DEVICE is a state, not a fault: a
            // restored phone shows its grid before it fetches an original.
            Ok(Located::Nowhere) => absent("This file has not reached this device yet."),
            Err(error) => {
                // The store itself is unhappy: a corrupt blob, a permission.
                // Logged with its detail and reported without it, because a
                // store's words are not a member's.
                tracing::warn!("the content store could not answer for {hash}: {error}");
                absent("Centraid could not open this file.")
            }
        }
    }
}

/// The entities whose search text a blob's derivatives are part of: the
/// documents and photographs whose bytes it is.
pub(crate) fn owners_of_blob(connection: &Connection, hash: &str) -> Result<Vec<String>> {
    let Some(bytes) = decode_hash(hash) else {
        return Ok(Vec::new());
    };
    Ok(connection
        .prepare_cached(
            "SELECT id FROM document WHERE blob = ?1 UNION SELECT id FROM photo WHERE blob = ?1",
        )?
        .query_map([bytes.as_slice()], |row| crate::id::get_id(row, 0))?
        .collect::<rusqlite::Result<Vec<_>>>()?)
}

#[cfg(test)]
mod tests {
    use super::extension_for;

    #[test]
    fn extensions_normalize_parameters_and_aliases() {
        assert_eq!(
            extension_for(" Text/X-Markdown ; charset=UTF-8"),
            Some("md")
        );
        assert_eq!(extension_for("audio/x-m4a"), Some("m4a"));
        assert_eq!(extension_for("application/octet-stream"), None);
    }
}
