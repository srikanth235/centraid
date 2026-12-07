//! PHOTOS' ORIGINALS AS ONE ARCHIVE (#1185): `photo.export_zip`, every photograph and video that
//! is not in the trash (all of them, or one album's) as a stored zip written to a file, never
//! built in memory (owner decision D17).
//!
//! The archive holds the ORIGINAL bytes of each photograph (the blob the photograph is over, never
//! a thumbnail or another rendition), named by when it was taken: `2025/2025-07-01 123000.jpg`.
//! The time is the capture time on the clock where it was taken (the stored time plus the stored
//! offset), or the day it was imported when the file says none. Two photographs with the same
//! second get ` 2`, ` 3` before the extension, so nothing overwrites anything. An edit is its own
//! photograph in the library, so it is its own file; the archive carries no edit instructions
//! and does not rewrite a place (the file is exactly what was stored).
//!
//! The zip is written to the store's staging folder ([`BlobStore::staging_dir`]), emptied first;
//! the shell deletes the file once the save sheet is done with it. The command answers `{path,
//! name, media_type, count, missing, left_out}`: `missing` counts the photographs the archive could
//! not include (their bytes are not on this phone, freed up or still to arrive, or the file could
//! not be read) and `left_out` names the first of them, by the name each would have had; the
//! archive carries `Left out.txt` naming every one. It writes nothing to the vault.

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{BufWriter, Seek, Write};
use std::path::Path;

use rusqlite::Connection;

use crate::bytes::BlobStore;
use crate::commands::document::no_store;
use crate::commands::document_portable::{
    LeftOut, NOT_HERE, UNREADABLE, add_left_out, clear, left_out_json, unique,
};
use crate::commands::entity::lookup_live;
use crate::commands::note_portable::file_stem;
use crate::commands::{CommandCondition, CommandCtx, CommandDefinition, Idempotency};
use crate::error::{Result, VaultError};
use crate::model::Kind;
use crate::portable::zip::ZipWriter;

/// Where the archive goes, or why it cannot.
fn pre_export(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    if let Some(sentence) = no_store(ctx) {
        return Ok(Some(sentence));
    }
    if ctx.blobs().and_then(BlobStore::staging_dir).is_none() {
        return Ok(Some(
            "this vault has nowhere to stage a file for export".to_owned(),
        ));
    }
    let Some(id) = ctx.optional_str("album_id") else {
        return Ok(None);
    };
    Ok(match lookup_live(ctx.connection(), id)? {
        Err(sentence) => Some(sentence),
        Ok(found) if found.kind != Kind::Album => Some(format!(
            "“{}” is a {}, not an album",
            found.title,
            found.kind.noun()
        )),
        Ok(_) => None,
    })
}

/// The extension a file of this media type is saved with.
pub(crate) fn extension_of(media_type: &str) -> &'static str {
    match media_type.to_ascii_lowercase().as_str() {
        "image/jpeg" | "image/jpg" => "jpg",
        "image/png" => "png",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/heic" => "heic",
        "image/heif" => "heif",
        "image/avif" => "avif",
        "image/tiff" => "tiff",
        "image/bmp" => "bmp",
        "image/svg+xml" => "svg",
        "image/x-adobe-dng" | "image/dng" => "dng",
        "image/x-canon-cr2" => "cr2",
        "image/x-nikon-nef" => "nef",
        "image/x-sony-arw" => "arw",
        "image/x-fuji-raf" => "raf",
        "image/x-raw" => "raw",
        "video/mp4" => "mp4",
        "video/quicktime" => "mov",
        "video/webm" => "webm",
        "video/x-matroska" => "mkv",
        "video/3gpp" => "3gp",
        "video/mpeg" => "mpg",
        "application/pdf" => "pdf",
        _ => "bin",
    }
}

/// One photograph to write: its bytes' hash, its media type and its stamp (`YYYY-MM-DD HHMMSS`).
pub struct Item {
    pub id: String,
    pub blob: String,
    pub size: u64,
    pub media_type: String,
    pub stamp: Option<String>,
}

/// Every live photograph (or one album's) in the order it was taken, including Live Photo
/// motion clips (`motion_blob`) and RAW+JPEG companions (`companion_blob`).
pub fn live_photos(connection: &Connection, album: Option<&str>) -> Result<Vec<Item>> {
    let album_bytes = crate::id::parse_opt_id_bytes(album)?;
    // The capture time on the clock where it was taken, else the day the photograph was imported.
    let mut statement = connection.prepare_cached(
        "SELECT COALESCE(p.taken_at, e.created_at), e.n, p.id, p.blob, b.size, p.media_type,
                CASE WHEN p.taken_at IS NULL THEN 0 ELSE COALESCE(p.offset_min, 0) END,
                p.motion_blob, bm.size, p.companion_blob, bc.size, p.companion_media_type
           FROM entity e
           JOIN photo p ON p.id = e.id
           JOIN blob b ON b.hash = p.blob
           LEFT JOIN blob bm ON bm.hash = p.motion_blob
           LEFT JOIN blob bc ON bc.hash = p.companion_blob
          WHERE e.kind = 'photo' AND e.deleted_at IS NULL
            AND (?1 IS NULL OR EXISTS (SELECT 1 FROM edge m
                                        WHERE m.from_id = ?1 AND m.rel = 'contains'
                                          AND m.to_id = p.id))",
    )?;
    // Read through the entity index by kind, ordered here: the file keeps the order taken.
    let mut found = Vec::new();
    let mut rows = statement.query([album_bytes])?;
    while let Some(row) = rows.next()? {
        let at_ms: i64 = row.get(0)?;
        let n: i64 = row.get(1)?;
        let id = crate::id::get_id(row, 2)?;
        let offset_min: i64 = row.get(6)?;
        let local = crate::clock::format_iso_ms(at_ms + offset_min * 60_000);
        // `YYYY-MM-DDTHH:MM:SS.mmmZ` -> `YYYY-MM-DD HHMMSS`
        let stamp = format!(
            "{} {}{}{}",
            &local[0..10],
            &local[11..13],
            &local[14..16],
            &local[17..19],
        );
        found.push((
            (at_ms, n, 0_u8),
            Item {
                id: id.clone(),
                blob: crate::blob::encode_hash(&row.get::<_, Vec<u8>>(3)?),
                size: u64::try_from(row.get::<_, i64>(4)?).unwrap_or_default(),
                media_type: row.get(5)?,
                stamp: Some(stamp.clone()),
            },
        ));
        if let (Some(motion_raw), Some(motion_size)) = (
            row.get::<_, Option<Vec<u8>>>(7)?,
            row.get::<_, Option<i64>>(8)?,
        ) {
            found.push((
                (at_ms, n, 1_u8),
                Item {
                    id: id.clone(),
                    blob: crate::blob::encode_hash(&motion_raw),
                    size: u64::try_from(motion_size).unwrap_or_default(),
                    media_type: "video/quicktime".to_owned(),
                    stamp: Some(stamp.clone()),
                },
            ));
        }
        if let (Some(companion_raw), Some(companion_size), Some(companion_mt)) = (
            row.get::<_, Option<Vec<u8>>>(9)?,
            row.get::<_, Option<i64>>(10)?,
            row.get::<_, Option<String>>(11)?,
        ) {
            found.push((
                (at_ms, n, 2_u8),
                Item {
                    id,
                    blob: crate::blob::encode_hash(&companion_raw),
                    size: u64::try_from(companion_size).unwrap_or_default(),
                    media_type: companion_mt,
                    stamp: Some(stamp),
                },
            ));
        }
    }
    found.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(found.into_iter().map(|(_, item)| item).collect())
}

/// `photo.export_zip`: see the module header.
fn export_zip(ctx: &CommandCtx<'_, '_>) -> Result<serde_json::Value> {
    let (Some(blobs), connection) = (ctx.blobs(), ctx.connection()) else {
        return Err(VaultError::Invariant {
            context: "photo.export_zip ran without a content store".to_owned(),
        });
    };
    let Some(staging) = blobs.staging_dir() else {
        return Err(VaultError::Invariant {
            context: "photo.export_zip ran without a staging folder".to_owned(),
        });
    };
    let album = ctx.optional_str("album_id");
    let archive_name = match album {
        Some(id) => {
            let id_bytes = crate::id::parse_id_bytes(id)?;
            connection.query_row(
                "SELECT title FROM entity WHERE id = ?1",
                [id_bytes],
                |row| row.get::<_, String>(0),
            )?
        }
        None => "Photos".to_owned(),
    };
    let archive_name = match file_stem(&archive_name) {
        name if name.is_empty() => "Photos".to_owned(),
        name => name,
    };

    let items = live_photos(connection, album)?;

    clear(&staging)?;
    let target = staging.join("export.zip");
    match write_archive(blobs, &target, items) {
        Ok((count, left)) => Ok(serde_json::json!({
            "path": target.to_string_lossy(),
            "name": format!("{archive_name}.zip"),
            "media_type": "application/zip",
            "count": count,
            "missing": left.len(),
            "left_out": left_out_json(&left),
        })),
        Err(error) => {
            // A half-written archive is plaintext nobody asked to keep.
            let _ = fs::remove_file(&target);
            Err(error)
        }
    }
}

/// The archive itself: each original streamed from the store's file. Returns how many went in
/// and the originals it could not include.
fn write_archive(
    blobs: &(dyn BlobStore + Send + Sync),
    target: &Path,
    items: Vec<Item>,
) -> Result<(u64, Vec<LeftOut>)> {
    let mut zip = ZipWriter::new(BufWriter::new(File::create(target)?));
    let (added, left) = add_photos(&mut zip, blobs, items, "")?;
    add_left_out(&mut zip, &left)?;
    zip.finish()?;
    Ok((added, left))
}

/// Stream each photograph's original into `zip` under `prefix` (empty, or a folder name ending in
/// `/`), named by when it was taken. Returns how many went in and the photographs it could not
/// include (bytes not on this phone, or a file that cannot be read), each named as it would have
/// been. The whole-vault export writes the same entries under `Photos/`.
pub fn add_photos<W: Write + Seek>(
    zip: &mut ZipWriter<W>,
    blobs: &(dyn BlobStore + Send + Sync),
    items: Vec<Item>,
    prefix: &str,
) -> Result<(u64, Vec<LeftOut>)> {
    let mut used: BTreeSet<String> = BTreeSet::new();
    let mut added = 0_u64;
    let mut left: Vec<LeftOut> = Vec::new();
    for item in items {
        let extension = extension_of(&item.media_type);
        let name = match item.stamp {
            Some(stamp) => format!("{}/{stamp}.{extension}", stamp.get(..4).unwrap_or("0000")),
            None => format!(
                "Undated/{}.{extension}",
                item.blob.chars().take(12).collect::<String>()
            ),
        };
        let located = blobs.locate(&item.blob);
        match located {
            Ok(crate::bytes::Located::Store(path)) => {
                let Some((file, size)) = File::open(path).ok().and_then(|file| {
                    let size = file.metadata().ok()?.len();
                    Some((file, size))
                }) else {
                    left.push(LeftOut {
                        name: format!("{prefix}{name}"),
                        why: UNREADABLE,
                    });
                    continue;
                };
                let name = unique(&mut used, format!("{prefix}{name}"));
                zip.add(&name, size, file)?;
                added += 1;
            }
            Ok(crate::bytes::Located::OsLibrary(os_ref)) => {
                if let Some((file, size)) = File::open(&os_ref).ok().and_then(|file| {
                    let size = file.metadata().ok()?.len();
                    Some((file, size))
                }) {
                    let name = unique(&mut used, format!("{prefix}{name}"));
                    zip.add(&name, size, file)?;
                    added += 1;
                } else if let Ok(bytes) = blobs.get(&item.blob) {
                    let name = unique(&mut used, format!("{prefix}{name}"));
                    zip.add(&name, bytes.len() as u64, bytes.as_slice())?;
                    added += 1;
                } else {
                    left.push(LeftOut {
                        name: format!("{prefix}{name}"),
                        why: "stored in the phone's photo library",
                    });
                }
            }
            Ok(crate::bytes::Located::Nowhere) => {
                left.push(LeftOut {
                    name: format!("{prefix}{name}"),
                    why: NOT_HERE,
                });
            }
            Err(_) => {
                left.push(LeftOut {
                    name: format!("{prefix}{name}"),
                    why: UNREADABLE,
                });
            }
        }
    }
    Ok((added, left))
}

const SCHEMA: &str = r#"{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "album_id": { "type": ["string", "null"] }
  }
}"#;

#[must_use]
pub fn definitions() -> Vec<CommandDefinition> {
    const EXPORT: &[CommandCondition] = &[CommandCondition {
        predicate: "photo_export_has_a_store_a_staging_folder_and_an_album_that_exists",
        check: pre_export,
    }];
    vec![CommandDefinition::plain(
        "photo.export_zip",
        "photo",
        SCHEMA,
        Idempotency::Idempotent,
        EXPORT,
        export_zip,
    )]
}
