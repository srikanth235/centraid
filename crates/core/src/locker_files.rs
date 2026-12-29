//! Files kept on a Locker item (#1301): sealed as they are taken in, opened into memory alone. The
//! file's name and media type are sealed beside its bytes, so the row says only that it is a file.

use std::fs::File;
use std::path::Path;

use centraid_vault::blob::{base_media_type, sniff_media_type};
use centraid_vault::commands::locker::reads;
use centraid_vault::custody::sealed_file::{
    DEFAULT_CHUNK_BYTES, OpenReader, seal_bytes, sealed_len,
};
use zeroize::Zeroizing;

use crate::error::{CoreError, Result};
use crate::handle::HandleState;
use crate::locker_import::{Unread, held_whole, locked, open_session};
use crate::rooms::RoomCtx;

/// Said in words as 20 MB.
pub const MOST_BYTES: usize = 20_000_000;
/// The most files one item holds; its page opens the name of each.
pub const MOST_FILES: usize = 50;
pub const MOST_NAME: usize = 200;

/// What is sealed beside a file's bytes.
#[derive(Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FileNote {
    pub name: String,
    pub media_type: String,
    pub bytes: u64,
}

impl std::fmt::Debug for FileNote {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FileNote")
    }
}

pub struct OpenedFile {
    pub note: FileNote,
    pub data: Zeroizing<Vec<u8>>,
}

impl std::fmt::Debug for OpenedFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("OpenedFile")
    }
}

/// The file at `path`, sealed into the store: the input of `locker.set_field`. `path` is this app's own
/// temporary copy, deleted before a byte of it is looked at.
///
/// # Errors
/// Locker is locked, or the file is not one Locker keeps.
pub(crate) fn sealed(
    state: &HandleState,
    item_id: &str,
    path: &Path,
    name: &str,
    media_type: &str,
) -> Result<serde_json::Value> {
    let source = File::open(path);
    let _ = std::fs::remove_file(path);
    let (key, key_id, epoch) = open_session(state)?;
    let plain = held_whole(source, MOST_BYTES).map_err(|unread| {
        refused(match unread {
            Unread::TooLarge => crate::words::file_too_large(),
            Unread::Io(_) => crate::words::file_unread(),
        })
    })?;
    if plain.is_empty() {
        return Err(refused(crate::words::file_empty()));
    }
    let media_type =
        kept_as(&plain, media_type).ok_or_else(|| refused(crate::words::file_kind()))?;
    let (held, field_id) = state.with_vault(|vault| {
        let held = vault.read(|connection| reads::files_held(connection, item_id))?;
        Ok((held, vault.ids().next()))
    })?;
    if held >= MOST_FILES {
        return Err(refused(crate::words::file_too_many()));
    }
    let value = note_cell(
        state,
        &field_id,
        &FileNote {
            name: named(name).unwrap_or_else(|| crate::words::file_label().to_owned()),
            media_type,
            bytes: plain.len() as u64,
        },
    )?;
    let sealed = seal_bytes(&plain, key.as_bytes(), &key_id, &field_id)
        .map_err(|_| refused(crate::words::file_unread()))?;
    drop(plain);
    let blob = state.with_vault(|vault| {
        let store = vault
            .blobs()
            .ok_or_else(|| refused(crate::words::locker_not_saved()))?;
        store
            .put(&sealed)
            .map_err(|_| refused(crate::words::locker_not_saved()))
    })?;
    if RoomCtx::locker_epoch(state) != epoch {
        return Err(locked());
    }
    Ok(serde_json::json!({
        "item_id": item_id,
        "field_id": field_id,
        "kind": "file",
        "label": crate::words::file_label(),
        "value": value,
        "key_id": key_id,
        "blob": blob,
    }))
}

/// What a file is called and what it is.
///
/// # Errors
/// Locker is locked, or the note does not open.
pub(crate) fn note(state: &HandleState, item_id: &str, field_id: &str) -> Result<FileNote> {
    read_note(state, item_id, field_id, false)
}

/// The input of `locker.set_field` that calls the file `name`.
///
/// # Errors
/// Locker is locked, the file is gone, or `name` is empty.
pub(crate) fn renamed(
    state: &HandleState,
    item_id: &str,
    field_id: &str,
    name: &str,
) -> Result<serde_json::Value> {
    let name = named(name).ok_or_else(|| refused(crate::words::file_unnamed()))?;
    let (_, key_id, _) = open_session(state)?;
    let note = FileNote {
        name,
        ..read_note(state, item_id, field_id, false)?
    };
    Ok(serde_json::json!({
        "item_id": item_id,
        "field_id": field_id,
        "value": note_cell(state, field_id, &note)?,
        "key_id": key_id,
        "changed": false,
    }))
}

/// Open a file into memory and note the item's use.
///
/// # Errors
/// Locker is locked, the bytes are not on this phone, or they do not open.
pub(crate) fn opened(state: &HandleState, item_id: &str, field_id: &str) -> Result<OpenedFile> {
    let (key, key_id, epoch) = open_session(state)?;
    let note = read_note(state, item_id, field_id, true)?;
    let sealed = state.with_vault(|vault| {
        let blob = vault
            .locker_sealed_file(item_id, field_id, None)?
            .ok_or_else(|| refused(crate::words::file_not_opened()))?
            .blob;
        let store = vault
            .blobs()
            .ok_or_else(|| refused(crate::words::file_not_here()))?;
        match store.size(&blob) {
            Ok(size) if size > sealed_len(MOST_BYTES as u64, DEFAULT_CHUNK_BYTES) => {
                Err(refused(crate::words::file_too_large()))
            }
            Ok(_) => store
                .get(&blob)
                .map_err(|_| refused(crate::words::file_not_opened())),
            Err(_) => Err(refused(crate::words::file_not_here())),
        }
    })?;
    // Room for the whole file is taken once, so no smaller buffer is left behind with part of it.
    let mut data = Zeroizing::new(Vec::with_capacity(sealed.len()));
    OpenReader::new(&sealed[..], key.as_bytes(), &key_id, field_id)
        .and_then(|mut reader| Ok(std::io::Read::read_to_end(&mut reader, &mut data)?))
        .map_err(|_| refused(crate::words::file_not_opened()))?;
    if RoomCtx::locker_epoch(state) != epoch || !RoomCtx::locker_unlocked(state) {
        return Err(locked());
    }
    Ok(OpenedFile { note, data })
}

fn read_note(state: &HandleState, item_id: &str, field_id: &str, used: bool) -> Result<FileNote> {
    let text = state.locker_open_live_field(item_id, field_id, used, |vault| {
        Ok(vault
            .locker_sealed_file(item_id, field_id, None)?
            .map(|file| file.name))
    })?;
    serde_json::from_str(&text).map_err(|_| refused(crate::words::file_not_opened()))
}

fn note_cell(state: &HandleState, field_id: &str, note: &FileNote) -> Result<String> {
    let text = Zeroizing::new(
        serde_json::to_string(note).map_err(|_| refused(crate::words::locker_not_saved()))?,
    );
    RoomCtx::locker_seal_field(state, field_id, &text).map(|(value, _)| value)
}

/// `name` on one line and no longer than a name may be; `None` when nothing of it is left.
fn named(name: &str) -> Option<String> {
    let line: String = name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .chars()
        .filter(|letter| !letter.is_control())
        .take(MOST_NAME)
        .collect();
    let line = line.trim();
    (!line.is_empty()).then(|| line.to_owned())
}

/// The media type a file is kept as, by what its bytes are before what it was called; `None` for a kind
/// neither phone can show from memory.
fn kept_as(plain: &[u8], declared: &str) -> Option<String> {
    let declared = base_media_type(declared);
    let kept = match sniff_media_type(plain) {
        Some(
            known @ ("application/pdf" | "image/png" | "image/jpeg" | "image/webp" | "image/gif"),
        ) => known,
        Some("text/plain") => "text/plain",
        Some(_) => return None,
        None if is_heif(plain) => "image/heic",
        None if declared.starts_with("text/") && std::str::from_utf8(plain).is_ok() => "text/plain",
        None => return None,
    };
    Some(kept.to_owned())
}

fn is_heif(plain: &[u8]) -> bool {
    plain.get(4..8) == Some(b"ftyp")
        && plain.get(8..12).is_some_and(|brand| {
            [b"heic", b"heix", b"mif1", b"msf1"].contains(&brand.try_into().unwrap_or(b"    "))
        })
}

fn refused(sentence: &str) -> CoreError {
    CoreError::Refused {
        sentence: sentence.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_kept_by_what_its_bytes_are() {
        let heic = b"\0\0\0\x18ftypheic\0\0\0\0".as_slice();
        let long_text = format!("{}é", "a".repeat(4095));
        for (plain, declared, kept) in [
            (
                b"%PDF-1.7 made up".as_slice(),
                "image/jpeg",
                Some("application/pdf"),
            ),
            (&[0xFF, 0xD8, 0xFF, 0xE0], "", Some("image/jpeg")),
            (heic, "application/octet-stream", Some("image/heic")),
            (
                b"made-up words",
                "application/octet-stream",
                Some("text/plain"),
            ),
            (long_text.as_bytes(), "text/plain", Some("text/plain")),
            (b"<svg onload='x'/>", "image/svg+xml", None),
            (b"<!doctype html><p>x", "text/plain", None),
            (b"PK\x03\x04made-up", "application/zip", None),
            (b"\0\x01\x02made-up", "image/jpeg", None),
        ] {
            assert_eq!(kept_as(plain, declared).as_deref(), kept, "{declared}");
        }
    }

    #[test]
    fn a_name_is_one_line_with_no_folder() {
        assert_eq!(named("/tmp/made/scan.pdf").as_deref(), Some("scan.pdf"));
        assert_eq!(named("C:\\made\\scan.pdf").as_deref(), Some("scan.pdf"));
        assert_eq!(named(" Photo\npage ").as_deref(), Some("Photopage"));
        assert_eq!(named("made/").as_deref(), None);
        assert_eq!(
            named(&"é".repeat(300)).map(|name| name.chars().count()),
            Some(MOST_NAME)
        );
    }

    #[test]
    fn neither_a_note_nor_an_opened_file_prints_what_it_holds() {
        let note = FileNote {
            name: "made-up-name".to_owned(),
            media_type: "text/plain".to_owned(),
            bytes: 3,
        };
        let opened = OpenedFile {
            note: note.clone(),
            data: Zeroizing::new(b"abc".to_vec()),
        };
        assert_eq!(format!("{note:?} {opened:?}"), "FileNote OpenedFile");
    }
}
